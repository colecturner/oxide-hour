// Based on EA's ScriptActions.cpp (the client's actions), W3DView.cpp
// (the scripted camera), ParabolicEase.cpp, InGameUI.cpp (the military
// subtitle and the named timers), W3DDisplay.cpp (the letterbox),
// ScriptEngine.cpp (the screen fades) and W3DStatusCircle.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! What a map's scripts do to the client.
//!
//! The camera is the logic thread's [`LogicView`], the logic's
//! `TheTacticalView`: the script engine hands it the client's actions as
//! they run, and asks it whether the camera movement has finished and
//! whether time is frozen for it (`cameraModFreezeTime`). It runs the
//! camera moves of `W3DView` (`moveCameraTo`,
//! `moveCameraAlongWaypointPath`, `rotateCamera`, `rotateCameraToward*`,
//! `zoomCamera`, `pitchCamera`, `resetCamera`, `lookAt` and the
//! `cameraMod*` changes), stepped by `updateCameraMovements` a
//! `TheW3DFrameLengthInMsec` at a time before each logic update, and the
//! time multiplier, which draws (and moves the camera) only every few
//! frames while the logic runs as fast as it can. The window shows the
//! pose it gives.
//!
//! The logic also keeps the other client actions
//! (`ScriptEngine::client_actions`); the logic thread resolves their
//! waypoints into [`ScriptEvent`]s (and plays their sounds), and the window
//! applies them to its [`ScriptUi`] once a client update:
//!
//! - the letterbox (`doLetterBoxMode`: the control bar hides and black bars
//!   fade in over `LETTER_BOX_FADE_TIME`), the disabled input
//!   (`doDisableInput`), the radar's hiding and forcing;
//! - the military subtitle (`InGameUI::militarySubtitle`, typed out a
//!   letter at a time), `DISPLAY_TEXT`'s message, the named timers and
//!   counters (`addNamedTimer`), the in-game popup message;
//! - the screen fades (`ScriptEngine::setFade`, `updateFades`), which a
//!   new map starts as a fade in from black.
//!
//! Not here: the motion blur, black and white and shaker filters (a
//! motion blur jump takes the path retail takes when the filter cannot be
//! set up: the camera looks at the waypoint at once), the sky box, the
//! camera following or tethering an object, the cinematic text and the
//! movies.

use crate::hud::{Blend, HudFrame};
use crate::picking::HeightGrid;
use crate::view_fx::{FilterDraw, FilterOp, ViewFilters};
use iron_dunes_logic::object::{NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::script_engine::ScriptView;
use iron_dunes_map::script::ScriptAction;
use iron_dunes_map::script_templates::action;
use iron_dunes_map::terrain_logic::Waypoint;
use std::collections::BTreeMap;
use std::time::Instant;

/// `TheW3DFrameLengthInMsec`: `1000/LOGICFRAMES_PER_SECOND`.
const FRAME_MS: i32 = 1000 / 30;
/// `MAX_WAYPOINTS`.
const MAX_WAYPOINTS: usize = 25;
/// `TERRAIN_SAMPLE_SIZE`.
const TERRAIN_SAMPLE_SIZE: f32 = 40.0;
/// `MAP_XY_FACTOR`.
const MAP_XY_FACTOR: f32 = 10.0;
const PI: f32 = std::f32::consts::PI;
/// `SUBTITLE_DURATION` (ms) of a speech's subtitle.
const SUBTITLE_DURATION: i32 = 8000;
/// `MAX_SUBTITLE_LINES`.
const MAX_SUBTITLE_LINES: usize = 4;
/// `LETTER_BOX_FADE_TIME`, in seconds.
const LETTER_BOX_FADE_TIME: f32 = 1.0;
/// `FRAMES_TO_FADE_IN_AT_START`.
const FRAMES_TO_FADE_IN_AT_START: i32 = 33;
/// `MilitaryCaptionPosition` (`InGameUI.ini`), on an 800 by 600 screen.
const CAPTION_POSITION: [f32; 2] = [10.0, 340.0];
/// `MilitaryCaptionColor`.
const CAPTION_COLOUR: [u8; 4] = [255, 255, 255, 255];
/// `MilitaryCaptionSpeed` and `MilitaryCaptionDelayMS` (`Language.ini`).
const CAPTION_SPEED: u32 = 1;
const CAPTION_DELAY_MS: u32 = 750;
/// `NamedTimerCountdownPosition`, a fraction of the screen.
const TIMER_POSITION: [f32; 2] = [0.90, 0.666];

/// The HUD text scale of a 10 or 12 point font, and its line height.
const TEXT_SCALE: f32 = 1.5;
const LINE_HEIGHT: f32 = 14.0;

/// A camera change, its waypoints found by the logic thread.
#[derive(Debug, Clone, PartialEq)]
pub enum CameraOp {
    /// `moveCameraTo` (`MOVE_CAMERA_TO`).
    MoveTo {
        to: [f32; 2],
        ms: i32,
        ease_in: f32,
        ease_out: f32,
    },
    /// `moveCameraAlongWaypointPath`: the path's waypoints by their first
    /// links.
    AlongPath {
        points: Vec<[f32; 2]>,
        ms: i32,
        shutter_ms: i32,
        ease_in: f32,
        ease_out: f32,
    },
    /// `doSetupCamera`.
    Setup {
        at: [f32; 2],
        zoom: f32,
        pitch: f32,
        look: [f32; 2],
    },
    LookToward([f32; 2]),
    FinalLookToward([f32; 2]),
    Zoom {
        zoom: f32,
        ms: i32,
        ease_in: f32,
        ease_out: f32,
    },
    Pitch {
        pitch: f32,
        ms: i32,
        ease_in: f32,
        ease_out: f32,
    },
    Rotate {
        rotations: f32,
        ms: i32,
        ease_in: f32,
        ease_out: f32,
    },
    /// `rotateCameraTowardPosition` (`CAMERA_LOOK_TOWARD_WAYPOINT`).
    RotateToward {
        at: [f32; 2],
        ms: i32,
        ease_in: f32,
        ease_out: f32,
        reverse: bool,
    },
    Reset {
        at: [f32; 2],
        ms: i32,
        ease_in: f32,
        ease_out: f32,
    },
    FinalZoom {
        zoom: f32,
        ease_in: f32,
        ease_out: f32,
    },
    FinalPitch {
        pitch: f32,
        ease_in: f32,
        ease_out: f32,
    },
    FreezeAngle,
    /// `rotateCameraTowardObject` (`CAMERA_LOOK_TOWARD_OBJECT`), with
    /// where the object is.
    RotateTowardObject {
        id: ObjectId,
        at: [f32; 2],
        ms: i32,
        hold_ms: i32,
        ease_in: f32,
        ease_out: f32,
    },
    /// `lookAt`.
    LookAt([f32; 2]),
    /// `setTimeMultiplier` (`SET_VISUAL_SPEED_MULTIPLIER`).
    TimeMultiplier(i32),
    /// `cameraModFinalTimeMultiplier`.
    FinalTimeMultiplier(i32),
    /// `cameraModRollingAverage`.
    RollingAverage(i32),
    /// `cameraModFreezeTime`.
    FreezeTime,
    /// `setCameraLock`, `snapToCameraLock` when `snap`, and
    /// `setSnapMode`: `CAMERA_FOLLOW_NAMED` (`LOCK_FOLLOW`) and
    /// `CAMERA_TETHER_NAMED` (`LOCK_TETHER` with its play).
    Lock {
        id: ObjectId,
        snap: bool,
        tether: Option<f32>,
    },
    /// `setCameraLock(INVALID_ID)`: `CAMERA_STOP_FOLLOW` and
    /// `CAMERA_STOP_TETHER_NAMED`.
    Unlock,
}

/// What the view sees of an object it tracks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tracked {
    pub pos: [f32; 3],
    pub orientation: f32,
    /// `isUsingAirborneLocomotor() && isAboveTerrainOrWater()`.
    pub flying: bool,
}

/// `m_cameraLock` with its `m_lockType` and `m_lockDist`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CameraLock {
    id: ObjectId,
    /// `LOCK_TETHER`'s play; `None` follows.
    tether: Option<f32>,
}

/// `ScriptEngine::TFade`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FadeKind {
    Add,
    Subtract,
    Saturate,
    Multiply,
}

/// A client action for the window.
#[derive(Debug, Clone, PartialEq)]
pub enum ScriptEvent {
    Letterbox(bool),
    /// `View::shake` of a `CameraShakeType` at a point, or (`SCREEN_SHAKE`)
    /// where the view looks.
    Shake {
        at: Option<[f32; 2]>,
        kind: usize,
    },
    /// `doC3CameraShake` (`CAMERA_ADD_SHAKER_AT`): `amplitude` degrees for
    /// `seconds` within `radius` of the waypoint.
    Shaker {
        at: [f32; 3],
        amplitude: f32,
        seconds: f32,
        radius: f32,
    },
    Input(bool),
    /// `militarySubtitle(label, duration)`.
    Caption {
        label: Vec<u8>,
        ms: i32,
    },
    /// `doSpeechPlay`'s subtitle, `DIALOGEVENT:<speech>Subtitle`, shown
    /// when the table has it and it does not start with `*`.
    SpeechSubtitle(Vec<u8>),
    /// `InGameUI::message`.
    Message(Vec<u8>),
    Popup {
        label: Vec<u8>,
        x: i32,
        y: i32,
        width: i32,
        pause: bool,
    },
    /// `TheRadar->hide`.
    RadarHidden(bool),
    /// `forceOn`.
    RadarForced(bool),
    /// `addNamedTimer` of a counter.
    Timer {
        counter: Vec<u8>,
        label: Vec<u8>,
        countdown: bool,
    },
    HideTimer(Vec<u8>),
    /// `showNamedTimerDisplay`.
    TimerDisplay(bool),
    /// `setSuperweaponDisplayEnabledByScript`.
    SuperweaponDisplay(bool),
    Fade {
        kind: FadeKind,
        min: f32,
        max: f32,
        increase: i32,
        hold: i32,
        decrease: i32,
    },
}

/// A script's sound, for the logic thread's audio.
#[derive(Debug, Clone, PartialEq)]
pub struct ScriptSound {
    pub event: Vec<u8>,
    pub at: Option<[f32; 3]>,
    /// `doMusicTrackChange`'s new track, and whether the old one fades
    /// out (`AHSV_StopTheMusicFade`). Its fade in (`setShouldFade`) is
    /// never read by retail's audio.
    pub music: bool,
    pub fade: bool,
}

/// `TheTerrainLogic->getWaypointByName`: the first of that name.
fn waypoint<'a>(waypoints: &'a [Waypoint], name: &[u8]) -> Option<&'a Waypoint> {
    waypoints.iter().find(|w| w.name == name)
}

/// `Real` seconds as the `Int` milliseconds the view takes.
fn ms(seconds: f32) -> i32 {
    (seconds * 1000.0) as i32
}

/// A client's action as the view's camera takes it, its waypoints and
/// objects found (`ScriptActions::executeAction`'s camera cases).
pub fn camera_op(
    a: &ScriptAction,
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
) -> Option<CameraOp> {
    let waypoints = ctx.terrain.map_or(&[][..], |t| t.waypoints);
    let at = |name: &[u8]| waypoint(waypoints, name).map(|w| [w.location[0], w.location[1]]);
    let p = &a.parameters;
    let real = |i: usize| p.get(i).map_or(0.0, |p| p.real);
    let int = |i: usize| p.get(i).map_or(0, |p| p.int);
    let string = |i: usize| p.get(i).map_or(Vec::new(), |p| p.string.clone());
    let camera = Some;
    match a.action_type {
        action::MOVE_CAMERA_TO => at(&string(0)).and_then(|to| {
            camera(CameraOp::MoveTo {
                to,
                ms: ms(real(1)),
                ease_in: real(3) * 1000.0,
                ease_out: real(4) * 1000.0,
            })
        }),
        action::MOVE_CAMERA_ALONG_WAYPOINT_PATH => {
            let start = waypoints.iter().position(|w| w.name == string(0));
            start.and_then(|start| {
                // Each waypoint's first link, as far as the path
                // goes (`MAX_WAYPOINTS` at most, with the start).
                let mut points = Vec::new();
                let mut next = Some(start);
                while let Some(i) = next {
                    if points.len() >= MAX_WAYPOINTS - 1 {
                        break;
                    }
                    let w = &waypoints[i];
                    points.push([w.location[0], w.location[1]]);
                    next = w.links.first().copied();
                }
                camera(CameraOp::AlongPath {
                    points,
                    ms: ms(real(1)),
                    shutter_ms: ms(real(2)),
                    ease_in: real(3) * 1000.0,
                    ease_out: real(4) * 1000.0,
                })
            })
        }
        action::SETUP_CAMERA => match (at(&string(0)), at(&string(3))) {
            (Some(at), Some(look)) => camera(CameraOp::Setup {
                at,
                zoom: real(1),
                pitch: real(2),
                look,
            }),
            _ => None,
        },
        action::CAMERA_MOD_LOOK_TOWARD => {
            at(&string(0)).and_then(|w| camera(CameraOp::LookToward(w)))
        }
        action::CAMERA_MOD_FINAL_LOOK_TOWARD => {
            at(&string(0)).and_then(|w| camera(CameraOp::FinalLookToward(w)))
        }
        action::ZOOM_CAMERA => camera(CameraOp::Zoom {
            zoom: real(0),
            ms: ms(real(1)),
            ease_in: real(2) * 1000.0,
            ease_out: real(3) * 1000.0,
        }),
        action::PITCH_CAMERA => camera(CameraOp::Pitch {
            pitch: real(0),
            ms: ms(real(1)),
            ease_in: real(2) * 1000.0,
            ease_out: real(3) * 1000.0,
        }),
        action::ROTATE_CAMERA => camera(CameraOp::Rotate {
            rotations: real(0),
            ms: ms(real(1)),
            ease_in: real(2) * 1000.0,
            ease_out: real(3) * 1000.0,
        }),
        action::CAMERA_LOOK_TOWARD_WAYPOINT => at(&string(0)).and_then(|w| {
            camera(CameraOp::RotateToward {
                at: w,
                ms: ms(real(1)),
                ease_in: real(2) * 1000.0,
                ease_out: real(3) * 1000.0,
                reverse: int(4) != 0,
            })
        }),
        action::RESET_CAMERA => at(&string(0)).and_then(|w| {
            camera(CameraOp::Reset {
                at: w,
                ms: ms(real(1)),
                ease_in: real(2) * 1000.0,
                ease_out: real(3) * 1000.0,
            })
        }),
        action::CAMERA_MOD_SET_FINAL_ZOOM => camera(CameraOp::FinalZoom {
            zoom: real(0),
            ease_in: real(1),
            ease_out: real(2),
        }),
        action::CAMERA_MOD_SET_FINAL_PITCH => camera(CameraOp::FinalPitch {
            pitch: real(0),
            ease_in: real(1),
            ease_out: real(2),
        }),
        action::CAMERA_MOD_FREEZE_ANGLE => camera(CameraOp::FreezeAngle),
        // `doRotateCameraTowardObject`: nothing for a unit not there.
        action::CAMERA_LOOK_TOWARD_OBJECT => {
            let unit = iron_dunes_logic::script_engine::unit_named(list, &string(0))?;
            let o = &list.objects[unit];
            camera(CameraOp::RotateTowardObject {
                id: o.id,
                at: [o.position[0], o.position[1]],
                ms: ms(real(1)),
                hold_ms: ms(real(2)),
                ease_in: real(3) * 1000.0,
                ease_out: real(4) * 1000.0,
            })
        }
        action::SET_VISUAL_SPEED_MULTIPLIER => camera(CameraOp::TimeMultiplier(int(0))),
        action::CAMERA_MOD_SET_FINAL_SPEED_MULTIPLIER => {
            camera(CameraOp::FinalTimeMultiplier(int(0)))
        }
        action::CAMERA_MOD_SET_ROLLING_AVERAGE => camera(CameraOp::RollingAverage(int(0))),
        action::CAMERA_MOD_FREEZE_TIME => camera(CameraOp::FreezeTime),
        // `doCameraFollowNamed` and `doCameraTetherNamed`: nothing for a
        // unit not there.
        action::CAMERA_FOLLOW_NAMED | action::CAMERA_TETHER_NAMED => {
            let unit = iron_dunes_logic::script_engine::unit_named(list, &string(0))?;
            camera(CameraOp::Lock {
                id: list.objects[unit].id,
                snap: int(1) != 0,
                tether: (a.action_type == action::CAMERA_TETHER_NAMED).then(|| real(2)),
            })
        }
        action::CAMERA_STOP_FOLLOW | action::CAMERA_STOP_TETHER_NAMED => camera(CameraOp::Unlock),
        _ => None,
    }
}

/// A script's view filter call (`doBlackWhiteMode`,
/// `doCameraMotionBlur`, `doCameraMotionBlurJump` and the follow modes);
/// a jump to no waypoint does nothing.
pub fn filter_op(a: &ScriptAction, ctx: &NewObjectContext<'_>) -> Option<FilterOp> {
    let waypoints = ctx.terrain.map_or(&[][..], |t| t.waypoints);
    let p = &a.parameters;
    let int = |i: usize| p.get(i).map_or(0, |p| p.int);
    let string = |i: usize| p.get(i).map_or(Vec::new(), |p| p.string.clone());
    match a.action_type {
        action::CAMERA_BW_MODE_BEGIN | action::CAMERA_BW_MODE_END => Some(FilterOp::Bw {
            begin: a.action_type == action::CAMERA_BW_MODE_BEGIN,
            frames: int(0),
        }),
        action::CAMERA_MOTION_BLUR => Some(FilterOp::Blur {
            zoom_in: int(0) != 0,
            saturate: int(1) != 0,
        }),
        action::CAMERA_MOTION_BLUR_JUMP => {
            waypoint(waypoints, &string(0)).map(|w| FilterOp::BlurJump {
                to: [w.location[0], w.location[1]],
                saturate: int(1) != 0,
            })
        }
        action::CAMERA_MOTION_BLUR_FOLLOW => Some(FilterOp::BlurFollow(int(0))),
        action::CAMERA_MOTION_BLUR_END_FOLLOW => Some(FilterOp::BlurEndFollow),
        _ => None,
    }
}

/// The client's actions as the window applies them, and their sounds.
pub fn resolve(
    actions: &[ScriptAction],
    _list: &ObjectList,
    ctx: &NewObjectContext<'_>,
) -> (Vec<ScriptEvent>, Vec<ScriptSound>) {
    let waypoints = ctx.terrain.map_or(&[][..], |t| t.waypoints);
    let mut events = Vec::new();
    let mut sounds = Vec::new();
    for a in actions {
        let p = &a.parameters;
        let real = |i: usize| p.get(i).map_or(0.0, |p| p.real);
        let int = |i: usize| p.get(i).map_or(0, |p| p.int);
        let string = |i: usize| p.get(i).map_or(Vec::new(), |p| p.string.clone());
        let event = match a.action_type {
            action::CAMERA_LETTERBOX_BEGIN => Some(ScriptEvent::Letterbox(true)),
            action::SCREEN_SHAKE => Some(ScriptEvent::Shake {
                at: None,
                kind: usize::try_from(int(0)).unwrap_or(usize::MAX),
            }),
            action::CAMERA_ADD_SHAKER_AT => {
                waypoint(waypoints, &string(0)).map(|w| ScriptEvent::Shaker {
                    at: w.location,
                    amplitude: real(1),
                    seconds: real(2),
                    radius: real(3),
                })
            }
            action::CAMERA_LETTERBOX_END => Some(ScriptEvent::Letterbox(false)),
            action::DISABLE_INPUT => Some(ScriptEvent::Input(false)),
            action::ENABLE_INPUT => Some(ScriptEvent::Input(true)),
            action::SHOW_MILITARY_CAPTION => Some(ScriptEvent::Caption {
                label: string(0),
                ms: int(1),
            }),
            action::DISPLAY_TEXT => Some(ScriptEvent::Message(string(0))),
            action::INGAME_POPUP_MESSAGE => Some(ScriptEvent::Popup {
                label: string(0),
                x: int(1),
                y: int(2),
                width: int(3),
                pause: int(4) != 0,
            }),
            action::RADAR_DISABLE => Some(ScriptEvent::RadarHidden(true)),
            action::RADAR_ENABLE => Some(ScriptEvent::RadarHidden(false)),
            action::RADAR_FORCE_ENABLE => Some(ScriptEvent::RadarForced(true)),
            action::RADAR_REVERT_TO_NORMAL => Some(ScriptEvent::RadarForced(false)),
            action::DISPLAY_COUNTDOWN_TIMER | action::DISPLAY_COUNTER => Some(ScriptEvent::Timer {
                counter: string(0),
                label: string(1),
                countdown: a.action_type == action::DISPLAY_COUNTDOWN_TIMER,
            }),
            action::HIDE_COUNTDOWN_TIMER | action::HIDE_COUNTER => {
                Some(ScriptEvent::HideTimer(string(0)))
            }
            action::ENABLE_COUNTDOWN_TIMER_DISPLAY => Some(ScriptEvent::TimerDisplay(true)),
            action::DISABLE_COUNTDOWN_TIMER_DISPLAY => Some(ScriptEvent::TimerDisplay(false)),
            action::ENABLE_SPECIAL_POWER_DISPLAY => Some(ScriptEvent::SuperweaponDisplay(true)),
            action::DISABLE_SPECIAL_POWER_DISPLAY => Some(ScriptEvent::SuperweaponDisplay(false)),
            action::CAMERA_FADE_ADD
            | action::CAMERA_FADE_SUBTRACT
            | action::CAMERA_FADE_SATURATE
            | action::CAMERA_FADE_MULTIPLY => Some(ScriptEvent::Fade {
                kind: match a.action_type {
                    action::CAMERA_FADE_ADD => FadeKind::Add,
                    action::CAMERA_FADE_SUBTRACT => FadeKind::Subtract,
                    action::CAMERA_FADE_SATURATE => FadeKind::Saturate,
                    _ => FadeKind::Multiply,
                },
                min: real(0),
                max: real(1),
                increase: int(2),
                hold: int(3),
                decrease: int(4),
            }),
            action::SPEECH_PLAY => {
                sounds.push(ScriptSound {
                    event: string(0),
                    at: None,
                    music: false,
                    fade: false,
                });
                let mut label = b"DIALOGEVENT:".to_vec();
                label.extend_from_slice(&string(0));
                label.extend_from_slice(b"Subtitle");
                Some(ScriptEvent::SpeechSubtitle(label))
            }
            action::MUSIC_SET_TRACK => {
                sounds.push(ScriptSound {
                    event: string(0),
                    at: None,
                    music: true,
                    fade: int(1) != 0,
                });
                None
            }
            action::PLAY_SOUND_EFFECT => {
                sounds.push(ScriptSound {
                    event: string(0),
                    at: None,
                    music: false,
                    fade: false,
                });
                None
            }
            action::PLAY_SOUND_EFFECT_AT => {
                if let Some(w) = waypoint(waypoints, &string(1)) {
                    sounds.push(ScriptSound {
                        event: string(0),
                        at: Some(w.location),
                        music: false,
                        fade: false,
                    });
                }
                None
            }
            _ => None,
        };
        events.extend(event);
    }
    (events, sounds)
}

/// `ParabolicEase`: in and out as fractions of the time.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ease {
    in_: f32,
    out: f32,
}

impl Default for Ease {
    fn default() -> Self {
        Self::new(0.0, 0.0)
    }
}

impl Ease {
    /// `setEaseTimes`, clamped as its crash checks clamp.
    fn new(ease_in: f32, ease_out: f32) -> Self {
        let clamp = |v: f32| v.clamp(0.0, 1.0);
        let in_ = if (0.0..=1.0).contains(&ease_in) {
            ease_in
        } else {
            clamp(ease_in)
        };
        let out = 1.0 - ease_out;
        let out = if (0.0..=1.0).contains(&out) {
            out
        } else {
            clamp(out)
        };
        Self {
            in_: in_.min(out),
            out,
        }
    }

    /// `operator()`, whose `2.0` is a double.
    fn at(&self, param: f32) -> f32 {
        let param = param.clamp(0.0, 1.0);
        let (i, o, p) = (self.in_, self.out, param);
        let v0 = 1.0 + o - i;
        if p < i {
            p * p / (v0 * i)
        } else if p <= o {
            ((f64::from(i) + 2.0 * f64::from(p - i)) / f64::from(v0)) as f32
        } else {
            let (i, o, p, v0) = (f64::from(i), f64::from(o), f64::from(p), f64::from(v0));
            ((i + 2.0 * (o - i) + (2.0 * (p - o) + o * o - p * p) / (1.0 - o)) / v0) as f32
        }
    }
}

/// `normAngle`.
fn norm_angle(mut angle: f32) -> f32 {
    if !(-10.0 * PI..=10.0 * PI).contains(&angle) {
        angle = 0.0;
    }
    while angle < -PI {
        angle += 2.0 * PI;
    }
    while angle > PI {
        angle -= 2.0 * PI;
    }
    angle
}

/// The angle that looks from `from` toward `to` (the default camera is
/// turned a quarter), `None` closer than 0.1.
fn angle_toward(from: [f32; 2], to: [f32; 2]) -> Option<f32> {
    let dir = [to[0] - from[0], to[1] - from[1]];
    let length = (dir[0] * dir[0] + dir[1] * dir[1]).sqrt();
    if length < 0.1 {
        return None;
    }
    let mut angle = (dir[0] / length).clamp(-1.0, 1.0).acos();
    if dir[1] < 0.0 {
        angle = -angle;
    }
    Some(norm_angle(angle - PI / 2.0))
}

/// `TMoveAlongWaypointPathInfo`.
#[derive(Debug, Clone)]
struct PathInfo {
    num_waypoints: usize,
    waypoints: [[f32; 2]; MAX_WAYPOINTS + 2],
    way_seg_length: [f32; MAX_WAYPOINTS + 2],
    camera_angle: [f32; MAX_WAYPOINTS + 2],
    ground_height: [f32; MAX_WAYPOINTS + 2],
    total_time_ms: i32,
    elapsed_ms: i32,
    total_distance: f32,
    cur_seg_distance: f32,
    shutter: i32,
    cur_segment: usize,
    cur_shutter: i32,
    rolling_average_frames: i32,
    ease: Ease,
    /// `timeMultiplier`, by waypoint.
    time_multiplier: [i32; MAX_WAYPOINTS + 2],
}

impl Default for PathInfo {
    fn default() -> Self {
        Self {
            num_waypoints: 0,
            waypoints: [[0.0; 2]; MAX_WAYPOINTS + 2],
            way_seg_length: [0.0; MAX_WAYPOINTS + 2],
            camera_angle: [0.0; MAX_WAYPOINTS + 2],
            ground_height: [0.0; MAX_WAYPOINTS + 2],
            total_time_ms: 0,
            elapsed_ms: 0,
            total_distance: 0.0,
            cur_seg_distance: 0.0,
            shutter: 1,
            cur_segment: 1,
            cur_shutter: 1,
            rolling_average_frames: 1,
            ease: Ease::default(),
            time_multiplier: [1; MAX_WAYPOINTS + 2],
        }
    }
}

/// `TZoomCameraInfo` and `TPitchCameraInfo`.
#[derive(Debug, Clone, Copy, Default)]
struct Tween {
    num_frames: i32,
    cur_frame: i32,
    start: f32,
    end: f32,
    ease: Ease,
}

/// `TRotateCameraInfo`.
#[derive(Debug, Clone, Copy, Default)]
struct Rotation {
    num_frames: i32,
    num_hold_frames: i32,
    cur_frame: i32,
    start: f32,
    end: f32,
    ease: Ease,
    start_multiplier: i32,
    end_multiplier: i32,
    /// `trackObject`: the object and where it was last seen.
    track: Option<(ObjectId, [f32; 2])>,
}

/// `W3DView`'s scripted camera state: the view (`m_pos`, `m_angle`,
/// `m_zoom`, `m_FXPitch`, `m_groundLevel`), its movements, the time
/// multiplier and the freeze.
#[derive(Debug, Clone)]
pub struct ScriptCamera {
    pub pos: [f32; 2],
    pub angle: f32,
    pub zoom: f32,
    pub fx_pitch: f32,
    pub ground: f32,
    /// `m_cameraOffset.z`: `GlobalData::m_cameraHeight`.
    pub offset_z: f32,
    /// `m_maxHeightAboveGround`.
    pub max_height: f32,
    path: PathInfo,
    moving: bool,
    rotation: Rotation,
    rotating: bool,
    zooming: Option<Tween>,
    pitching: Option<Tween>,
    /// `m_timeMultiplier`.
    pub time_multiplier: i32,
    /// `m_freezeTimeForCameraMovement`.
    pub freeze_time: bool,
    lock: Option<CameraLock>,
    /// `m_snapImmediate`.
    snap_immediate: bool,
    /// `W3DView::update`'s static `followFactor`.
    follow_factor: f32,
}

impl Default for ScriptCamera {
    fn default() -> Self {
        Self {
            pos: [0.0; 2],
            angle: 0.0,
            zoom: 0.0,
            fx_pitch: 0.0,
            ground: 0.0,
            offset_z: 0.0,
            max_height: 0.0,
            path: PathInfo::default(),
            moving: false,
            rotation: Rotation::default(),
            rotating: false,
            zooming: None,
            pitching: None,
            time_multiplier: 1,
            freeze_time: false,
            lock: None,
            snap_immediate: false,
            follow_factor: -1.0,
        }
    }
}

impl ScriptCamera {
    /// Whether a movement is under way (`isCameraMovementFinished`'s
    /// opposite).
    pub fn busy(&self) -> bool {
        self.moving || self.rotating || self.zooming.is_some() || self.pitching.is_some()
    }

    /// `getHeightAroundPos`.
    fn height_around(grid: &HeightGrid, x: f32, y: f32) -> f32 {
        let s = TERRAIN_SAMPLE_SIZE;
        [(0.0, 0.0), (s, -s), (-s, -s), (s, s), (-s, s)]
            .iter()
            .map(|(dx, dy)| grid.at(x + dx, y + dy))
            .fold(f32::MIN, f32::max)
    }

    pub fn apply(&mut self, op: &CameraOp, grid: &HeightGrid) {
        match *op {
            CameraOp::MoveTo {
                to,
                ms,
                ease_in,
                ease_out,
            } => self.move_to(to, ms, true, ease_in, ease_out, grid),
            CameraOp::AlongPath {
                ref points,
                ms,
                shutter_ms,
                ease_in,
                ease_out,
            } => self.along_path(points, ms, shutter_ms, ease_in, ease_out, grid),
            CameraOp::Setup {
                at,
                zoom,
                pitch,
                look,
            } => {
                self.move_to(at, 0, true, 0.0, 0.0, grid);
                self.look_toward(look);
                self.final_pitch(pitch, 0.0, 0.0);
                self.final_zoom(zoom, 0.0, 0.0, grid);
            }
            CameraOp::LookToward(at) => self.look_toward(at),
            CameraOp::FinalLookToward(at) => self.final_look_toward(at),
            CameraOp::Zoom {
                zoom,
                ms,
                ease_in,
                ease_out,
            } => self.zoom_camera(zoom, ms, ease_in, ease_out),
            CameraOp::Pitch {
                pitch,
                ms,
                ease_in,
                ease_out,
            } => self.pitch_camera(pitch, ms, ease_in, ease_out),
            CameraOp::Rotate {
                rotations,
                ms,
                ease_in,
                ease_out,
            } => {
                let ms = ms.max(1);
                self.rotation = Rotation {
                    num_frames: (ms / FRAME_MS).max(1),
                    num_hold_frames: 0,
                    cur_frame: 0,
                    start: self.angle,
                    end: self.angle + 2.0 * PI * rotations,
                    ease: Ease::new(ease_in / ms as f32, ease_out / ms as f32),
                    start_multiplier: self.time_multiplier,
                    end_multiplier: self.time_multiplier,
                    track: None,
                };
                self.rotating = true;
                self.moving = false;
            }
            CameraOp::RotateToward {
                at,
                ms,
                ease_in,
                ease_out,
                reverse,
            } => {
                let ms = ms.max(1);
                let Some(mut angle) = angle_toward(self.pos, at) else {
                    return;
                };
                if reverse {
                    if self.angle < angle {
                        angle -= 2.0 * PI;
                    } else {
                        angle += 2.0 * PI;
                    }
                }
                self.rotation = Rotation {
                    num_frames: (ms / FRAME_MS).max(1),
                    num_hold_frames: 0,
                    cur_frame: 0,
                    start: self.angle,
                    end: angle,
                    ease: Ease::new(ease_in / ms as f32, ease_out / ms as f32),
                    start_multiplier: self.time_multiplier,
                    end_multiplier: self.time_multiplier,
                    track: None,
                };
                self.rotating = true;
                self.moving = false;
            }
            CameraOp::Reset {
                at,
                ms,
                ease_in,
                ease_out,
            } => {
                // `resetCamera`: to the default angle, zoom and pitch.
                self.move_to(at, ms, false, ease_in, ease_out, grid);
                self.path.camera_angle[2] = 0.0;
                self.angle = self.path.camera_angle[0];
                let desired = Self::height_around(grid, at[0], at[1]) + self.max_height;
                self.zoom_camera(desired / self.offset_z, ms, ease_in, ease_out);
                self.pitch_camera(1.0, ms, ease_in, ease_out);
            }
            CameraOp::FinalZoom {
                zoom,
                ease_in,
                ease_out,
            } => self.final_zoom(zoom, ease_in, ease_out, grid),
            CameraOp::FinalPitch {
                pitch,
                ease_in,
                ease_out,
            } => self.final_pitch(pitch, ease_in, ease_out),
            CameraOp::FreezeAngle => {
                if self.rotating {
                    self.rotation.start = self.angle;
                    self.rotation.end = self.angle;
                }
                if self.moving {
                    for i in 0..self.path.num_waypoints {
                        self.path.camera_angle[i + 1] = self.path.camera_angle[0];
                    }
                }
            }
            CameraOp::RotateTowardObject {
                id,
                at,
                ms,
                hold_ms,
                ease_in,
                ease_out,
            } => {
                let ms = ms.max(1);
                self.rotation = Rotation {
                    num_frames: (ms / FRAME_MS).max(1),
                    num_hold_frames: (hold_ms.max(0) / FRAME_MS).max(0),
                    cur_frame: 0,
                    // The start and end angles are the last rotation's.
                    ease: Ease::new(ease_in / ms as f32, ease_out / ms as f32),
                    start_multiplier: self.time_multiplier,
                    end_multiplier: self.time_multiplier,
                    track: Some((id, at)),
                    ..self.rotation
                };
                self.rotating = true;
                self.moving = false;
            }
            CameraOp::LookAt(at) => {
                // `lookAt` of a point on the ground (the waypoints are).
                self.pos = at;
                self.rotating = false;
                self.moving = false;
            }
            CameraOp::TimeMultiplier(n) => self.time_multiplier = n,
            CameraOp::FinalTimeMultiplier(n) => {
                // The zoom's and pitch's `endTimeMultiplier` are never read.
                if self.rotating {
                    self.rotation.end_multiplier = n;
                } else if self.moving {
                    let p = &mut self.path;
                    let mut cur_distance = 0.0;
                    for i in 0..p.num_waypoints {
                        cur_distance += p.way_seg_length[i];
                        let factor2 = cur_distance / p.total_distance;
                        let factor1 = 1.0 - factor2;
                        p.time_multiplier[i + 1] =
                            (0.5 + p.time_multiplier[i + 1] as f32 * factor1 + n as f32 * factor2)
                                .floor() as i32;
                    }
                } else {
                    self.time_multiplier = n;
                }
            }
            CameraOp::RollingAverage(n) => self.path.rolling_average_frames = n.max(1),
            CameraOp::FreezeTime => self.freeze_time = true,
            CameraOp::Lock { id, snap, tether } => {
                self.lock = Some(CameraLock { id, tether });
                if snap {
                    self.snap_immediate = true;
                }
            }
            CameraOp::Unlock => self.lock = None,
        }
    }

    /// Whether the camera follows or is tethered to an object.
    pub fn is_locked(&self) -> bool {
        self.lock.is_some()
    }

    /// The start of `W3DView::update`: a camera locked to an object
    /// stops its waypoint path and moves toward the object (at once when
    /// told to snap): following, by a factor that grows a twentieth an
    /// update; tethered, halfway to within a partition cell of it, then
    /// by a hundredth of its play. A followed flyer turns the camera to
    /// its heading. The lock ends with the object. True when the camera
    /// moved.
    fn follow_lock(
        &mut self,
        partition_cell: f32,
        object_at: &dyn Fn(ObjectId) -> Option<Tracked>,
    ) -> bool {
        let Some(lock) = self.lock else {
            self.follow_factor = -1.0;
            return false;
        };
        self.moving = false;
        let Some(object) = object_at(lock.id) else {
            self.lock = None;
            self.follow_factor = -1.0;
            return false;
        };
        if self.follow_factor < 0.0 {
            self.follow_factor = 0.05;
        } else {
            self.follow_factor = (self.follow_factor + 0.05).min(1.0);
        }
        let [ox, oy, oz] = object.pos;
        let mut pos = self.pos;
        let snap_thresh_sqr = partition_cell * partition_cell;
        let cur_dist_sqr = (pos[0] - ox) * (pos[0] - ox) + (pos[1] - oy) * (pos[1] - oy);
        if self.snap_immediate {
            pos = [ox, oy];
        } else {
            let (dx, dy) = (ox - pos[0], oy - pos[1]);
            match lock.tether {
                Some(_) if cur_dist_sqr >= snap_thresh_sqr => {
                    let ratio = 1.0 - snap_thresh_sqr / cur_dist_sqr;
                    pos[0] += dx * ratio * 0.5;
                    pos[1] += dy * ratio * 0.5;
                }
                Some(play) => {
                    let ratio = 0.01 * play;
                    pos[0] += dx * ratio;
                    pos[1] += dy * ratio;
                }
                None => {
                    pos[0] += dx * self.follow_factor;
                    pos[1] += dy * self.follow_factor;
                }
            }
        }
        self.pos = pos;
        if lock.tether.is_none() && object.flying {
            let old = norm_angle(self.angle);
            let ideal = norm_angle(object.orientation - std::f32::consts::FRAC_PI_2);
            let diff = norm_angle(ideal - old);
            if self.snap_immediate {
                self.angle = ideal;
            } else {
                self.angle += diff * 0.1;
            }
            self.angle = norm_angle(self.angle);
        }
        self.snap_immediate = false;
        self.ground = oz;
        true
    }

    /// `moveCameraTo`.
    fn move_to(
        &mut self,
        to: [f32; 2],
        ms: i32,
        orient: bool,
        ease_in: f32,
        ease_out: f32,
        grid: &HeightGrid,
    ) {
        let p = &mut self.path;
        p.waypoints[0] = self.pos;
        p.camera_angle[0] = self.angle;
        p.way_seg_length[0] = 0.0;
        p.waypoints[1] = self.pos;
        p.way_seg_length[1] = 0.0;
        p.waypoints[2] = to;
        p.way_seg_length[2] = 0.0;
        p.num_waypoints = 2;
        let ms = ms.max(1);
        p.total_time_ms = ms;
        p.shutter = 1;
        p.ease = Ease::new(ease_in / ms as f32, ease_out / ms as f32);
        p.cur_segment = 1;
        p.cur_seg_distance = 0.0;
        p.total_distance = 0.0;
        self.setup_waypoint_path(orient, grid);
        if self.path.total_time_ms == 1 {
            self.move_along_waypoint_path(1);
            self.moving = true;
        }
    }

    /// `moveCameraAlongWaypointPath`.
    fn along_path(
        &mut self,
        points: &[[f32; 2]],
        ms: i32,
        shutter_ms: i32,
        ease_in: f32,
        ease_out: f32,
        grid: &HeightGrid,
    ) {
        let p = &mut self.path;
        p.waypoints[0] = self.pos;
        p.camera_angle[0] = self.angle;
        p.way_seg_length[0] = 0.0;
        p.waypoints[1] = self.pos;
        p.num_waypoints = 1;
        let ms = ms.max(1);
        p.total_time_ms = ms;
        p.shutter = (shutter_ms / FRAME_MS).max(1);
        p.ease = Ease::new(ease_in / ms as f32, ease_out / ms as f32);
        for (k, &point) in points.iter().enumerate() {
            if p.num_waypoints >= MAX_WAYPOINTS {
                break;
            }
            let more = k + 1 < points.len();
            p.num_waypoints += 1;
            let n = p.num_waypoints;
            p.waypoints[n] = point;
            let d = [
                p.waypoints[n][0] - p.waypoints[n - 1][0],
                p.waypoints[n][1] - p.waypoints[n - 1][1],
            ];
            if (d[0] * d[0] + d[1] * d[1]).sqrt() < MAP_XY_FACTOR {
                if !more {
                    p.waypoints[n - 1] = p.waypoints[n];
                }
                p.num_waypoints -= 1;
            }
        }
        self.setup_waypoint_path(true, grid);
    }

    /// `setupWaypointPath`.
    fn setup_waypoint_path(&mut self, orient: bool, grid: &HeightGrid) {
        let angle_now = self.angle;
        let ground_now = self.ground;
        let p = &mut self.path;
        p.cur_segment = 1;
        p.cur_seg_distance = 0.0;
        p.total_distance = 0.0;
        p.rolling_average_frames = 1;
        let n = p.num_waypoints;
        let mut angle = angle_now;
        for i in 1..n {
            let d = [
                p.waypoints[i + 1][0] - p.waypoints[i][0],
                p.waypoints[i + 1][1] - p.waypoints[i][1],
            ];
            p.way_seg_length[i] = (d[0] * d[0] + d[1] * d[1]).sqrt();
            p.total_distance += p.way_seg_length[i];
            if orient {
                angle = (d[0] / p.way_seg_length[i]).clamp(-1.0, 1.0).acos();
                if d[1] < 0.0 {
                    angle = -angle;
                }
                angle = norm_angle(angle - PI / 2.0);
            }
            p.camera_angle[i] = angle;
        }
        p.camera_angle[1] = angle_now;
        if n >= 1 {
            p.camera_angle[n] = p.camera_angle[n - 1];
        }
        let mut i = n.saturating_sub(1);
        while i > 1 {
            p.camera_angle[i] = (p.camera_angle[i] + p.camera_angle[i - 1]) / 2.0;
            i -= 1;
        }
        p.way_seg_length[n + 1] = p.way_seg_length[n];
        if p.total_distance < 1.0 {
            p.way_seg_length[n.saturating_sub(1)] += 1.0 - p.total_distance;
            p.total_distance = 1.0;
        }
        let mut cur_distance = 0.0;
        let final_pos = p.waypoints[n];
        let new_ground = grid.at(final_pos[0], final_pos[1]);
        for i in 0..=n + 1 {
            let factor2 = cur_distance / p.total_distance;
            let factor1 = 1.0 - factor2;
            p.time_multiplier[i] = self.time_multiplier;
            p.ground_height[i] = ground_now * factor1 + new_ground * factor2;
            cur_distance += p.way_seg_length[i];
        }
        // The ends are padded for the interpolation.
        p.waypoints[n + 1] = p.waypoints[n];
        let (cur, prev) = (p.waypoints[n], p.waypoints[n.saturating_sub(1)]);
        p.waypoints[n + 1][0] += cur[0] - prev[0];
        p.waypoints[n + 1][1] += cur[1] - prev[1];
        p.camera_angle[n + 1] = p.camera_angle[n];
        p.ground_height[n + 1] = new_ground;
        let (cur, prev) = (p.waypoints[2], p.waypoints[1]);
        p.waypoints[0][0] -= cur[0] - prev[0];
        p.waypoints[0][1] -= cur[1] - prev[1];
        self.moving = n > 1;
        self.rotating = false;
        self.path.elapsed_ms = 0;
        self.path.cur_shutter = self.path.shutter;
    }

    /// The point a path's curve passes at waypoint `i`, for the looks
    /// toward a point.
    fn curve_point(&self, i: usize) -> [f32; 2] {
        let w = &self.path.waypoints;
        let factor = 0.5;
        let start = [(w[i - 1][0] + w[i][0]) / 2.0, (w[i - 1][1] + w[i][1]) / 2.0];
        let mid = w[i];
        let end = [(w[i][0] + w[i + 1][0]) / 2.0, (w[i][1] + w[i + 1][1]) / 2.0];
        [
            start[0]
                + factor * (end[0] - start[0])
                + (1.0 - factor) * factor * (mid[0] - end[0] + mid[0] - start[0]),
            start[1]
                + factor * (end[1] - start[1])
                + (1.0 - factor) * factor * (mid[1] - end[1] + mid[1] - start[1]),
        ]
    }

    /// `cameraModLookToward`.
    fn look_toward(&mut self, at: [f32; 2]) {
        if self.rotating || !self.moving {
            return;
        }
        for i in 2..=self.path.num_waypoints {
            let result = self.curve_point(i);
            if let Some(angle) = angle_toward(result, at) {
                self.path.camera_angle[i] = angle;
            }
        }
        if self.path.total_time_ms == 1 {
            self.move_along_waypoint_path(1);
            self.moving = true;
        }
    }

    /// `cameraModFinalLookToward`.
    fn final_look_toward(&mut self, at: [f32; 2]) {
        if self.rotating || !self.moving {
            return;
        }
        let n = self.path.num_waypoints;
        for i in n.saturating_sub(1).max(2)..=n {
            let result = self.curve_point(i);
            let Some(angle) = angle_toward(result, at) else {
                continue;
            };
            if i == n {
                self.path.camera_angle[i] = angle;
            } else {
                let delta = norm_angle(angle - self.path.camera_angle[i]);
                self.path.camera_angle[i] = norm_angle(self.path.camera_angle[i] + delta / 2.0);
            }
        }
    }

    /// `zoomCamera`.
    fn zoom_camera(&mut self, zoom: f32, ms: i32, ease_in: f32, ease_out: f32) {
        let ms = ms.max(1);
        self.zooming = Some(Tween {
            num_frames: (ms / FRAME_MS).max(1),
            cur_frame: 0,
            start: self.zoom,
            end: zoom,
            ease: Ease::new(ease_in / ms as f32, ease_out / ms as f32),
        });
    }

    /// `pitchCamera`: `m_FXPitch`.
    fn pitch_camera(&mut self, pitch: f32, ms: i32, ease_in: f32, ease_out: f32) {
        let ms = ms.max(1);
        self.pitching = Some(Tween {
            num_frames: (ms / FRAME_MS).max(1),
            cur_frame: 0,
            start: self.fx_pitch,
            end: pitch,
            ease: Ease::new(ease_in / ms as f32, ease_out / ms as f32),
        });
    }

    /// The time left of the rotation or the path, for the final zoom and
    /// pitch.
    fn time_left(&self) -> Option<f32> {
        if self.rotating {
            let r = &self.rotation;
            return Some(((r.num_frames + r.num_hold_frames - r.cur_frame) * FRAME_MS) as f32);
        }
        self.moving
            .then(|| (self.path.total_time_ms - self.path.elapsed_ms) as f32)
    }

    /// `cameraModFinalZoom`.
    fn final_zoom(&mut self, zoom: f32, ease_in: f32, ease_out: f32, grid: &HeightGrid) {
        let mut at = None;
        if self.rotating {
            at = Some(self.pos);
        }
        if self.moving {
            at = Some(self.path.waypoints[self.path.num_waypoints]);
        }
        let (Some(at), Some(time)) = (at, self.time_left()) else {
            return;
        };
        let max_zoom = (Self::height_around(grid, at[0], at[1]) + self.max_height) / self.offset_z;
        self.zoom_camera(
            zoom * max_zoom,
            time as i32,
            time * ease_in,
            time * ease_out,
        );
    }

    /// `cameraModFinalPitch`.
    fn final_pitch(&mut self, pitch: f32, ease_in: f32, ease_out: f32) {
        if let Some(time) = self.time_left() {
            self.pitch_camera(pitch, time as i32, time * ease_in, time * ease_out);
        }
    }

    /// `updateCameraMovements`: one frame of each movement, `object_at`
    /// where a tracked object is (none once it is gone).
    pub fn step(&mut self, object_at: &dyn Fn(ObjectId) -> Option<Tracked>) {
        if let Some(z) = &mut self.zooming {
            z.cur_frame += 1;
            if z.cur_frame <= z.num_frames {
                let f = z.ease.at(z.cur_frame as f32 / z.num_frames as f32);
                self.zoom = z.start + (z.end - z.start) * f;
            }
            if z.cur_frame >= z.num_frames {
                self.zoom = z.end;
                self.zooming = None;
            }
        }
        if let Some(t) = &mut self.pitching {
            t.cur_frame += 1;
            if t.cur_frame <= t.num_frames {
                let f = t.ease.at(t.cur_frame as f32 / t.num_frames as f32);
                self.fx_pitch = t.start + (t.end - t.start) * f;
            }
            if t.cur_frame >= t.num_frames {
                self.fx_pitch = t.end;
                self.pitching = None;
            }
        }
        if self.rotating {
            self.rotate_one_frame(object_at);
        } else if self.moving {
            self.move_along_waypoint_path(FRAME_MS);
        }
    }

    /// `rotateCameraOneFrame`.
    fn rotate_one_frame(&mut self, object_at: &dyn Fn(ObjectId) -> Option<Tracked>) {
        let r = &mut self.rotation;
        r.cur_frame += 1;
        // `REAL_TO_INT_FLOOR(0.5 + ...)` of the multiplier's change.
        let (start, end) = (r.start_multiplier, r.end_multiplier);
        let multiplier = |factor: f32| start + (0.5 + (end - start) as f32 * factor).floor() as i32;
        if let Some((id, seen)) = &mut r.track {
            if r.cur_frame <= r.num_frames + r.num_hold_frames {
                if let Some(at) = object_at(*id) {
                    *seen = [at.pos[0], at.pos[1]];
                }
                if let Some(angle) = angle_toward(self.pos, *seen) {
                    if r.cur_frame <= r.num_frames {
                        let factor = r.ease.at(r.cur_frame as f32 / r.num_frames as f32);
                        let diff = norm_angle(angle - self.angle) * factor;
                        self.angle = norm_angle(self.angle + diff);
                        self.time_multiplier = multiplier(factor);
                    } else {
                        self.angle = angle;
                    }
                }
            }
        } else if r.cur_frame <= r.num_frames {
            let factor = r.ease.at(r.cur_frame as f32 / r.num_frames as f32);
            self.angle = norm_angle(r.start + (r.end - r.start) * factor);
            self.time_multiplier = multiplier(factor);
        }
        if r.cur_frame >= r.num_frames + r.num_hold_frames {
            self.rotating = false;
            self.freeze_time = false;
            if r.track.is_none() {
                self.angle = r.end;
            }
        }
    }

    /// `moveAlongWaypointPath`.
    fn move_along_waypoint_path(&mut self, ms: i32) {
        let p = &mut self.path;
        p.elapsed_ms += ms;
        let n = p.num_waypoints;
        if p.elapsed_ms > p.total_time_ms {
            self.moving = false;
            self.freeze_time = false;
            self.angle = p.camera_angle[n];
            self.ground = p.ground_height[n];
            self.pos = p.waypoints[n];
            return;
        }
        let total = p.total_time_ms as f32;
        let delta =
            p.ease.at(p.elapsed_ms as f32 / total) - p.ease.at((p.elapsed_ms - ms) as f32 / total);
        p.cur_seg_distance += delta * p.total_distance;
        while p.cur_seg_distance >= p.way_seg_length[p.cur_segment] {
            p.cur_seg_distance -= p.way_seg_length[p.cur_segment];
            p.cur_segment += 1;
            if p.cur_segment >= n {
                // It ends after the next frame.
                p.total_time_ms = 0;
                return;
            }
        }
        let mut avg_factor = 1.0 / p.rolling_average_frames as f32;
        p.cur_shutter -= 1;
        if p.cur_shutter > 0 {
            return;
        }
        p.cur_shutter = p.shutter;
        let s = p.cur_segment;
        let mut factor = p.cur_seg_distance / p.way_seg_length[s];
        if s == n - 1 {
            avg_factor += (1.0 - avg_factor) * factor;
        }
        let factor1 = 1.0 - factor;
        let factor2 = 1.0 - factor1;
        let mut angle1 = p.camera_angle[s];
        let angle2 = p.camera_angle[s + 1];
        if angle2 - angle1 > PI {
            angle1 += 2.0 * PI;
        }
        if angle2 - angle1 < -PI {
            angle1 -= 2.0 * PI;
        }
        let angle = norm_angle(angle1 * factor1 + angle2 * factor2);
        let delta_angle = norm_angle(angle - self.angle);
        self.angle = norm_angle(self.angle + avg_factor * delta_angle);
        let multiplier =
            p.time_multiplier[s] as f32 * factor1 + p.time_multiplier[s + 1] as f32 * factor2;
        self.time_multiplier = (0.5 + multiplier).floor() as i32;
        self.ground = p.ground_height[s] * factor1 + p.ground_height[s + 1] * factor2;
        let w = &p.waypoints;
        let (start, mid, end);
        if factor < 0.5 {
            start = [(w[s - 1][0] + w[s][0]) / 2.0, (w[s - 1][1] + w[s][1]) / 2.0];
            mid = w[s];
            end = [(w[s][0] + w[s + 1][0]) / 2.0, (w[s][1] + w[s + 1][1]) / 2.0];
            factor += 0.5;
        } else {
            start = [(w[s][0] + w[s + 1][0]) / 2.0, (w[s][1] + w[s + 1][1]) / 2.0];
            mid = w[s + 1];
            end = [
                (w[s + 1][0] + w[s + 2][0]) / 2.0,
                (w[s + 1][1] + w[s + 2][1]) / 2.0,
            ];
            factor -= 0.5;
        }
        self.pos = [
            start[0]
                + factor * (end[0] - start[0])
                + (1.0 - factor) * factor * (mid[0] - end[0] + mid[0] - start[0]),
            start[1]
                + factor * (end[1] - start[1])
                + (1.0 - factor) * factor * (mid[1] - end[1] + mid[1] - start[1]),
        ];
    }
}

/// The window's camera as the scripted camera holds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ViewPose {
    pub target: [f32; 2],
    pub yaw: f32,
    pub ground: f32,
    /// The height above the ground.
    pub height: f32,
    pub fx_pitch: f32,
}

/// The logic thread's `TheTacticalView`: the scripted camera the script
/// engine moves, freezes and asks about.
#[derive(Debug)]
pub struct LogicView {
    pub camera: ScriptCamera,
    grid: HeightGrid,
    /// The last pose given to the window, counted.
    serial: u64,
    /// An action changed the camera since.
    touched: bool,
    /// `W3DDisplay::draw`'s `timeMultiplierCounter`.
    multiplier_counter: i32,
    /// The music track playing and the times it has played through.
    pub music: Option<(Vec<u8>, i32)>,
    /// `GlobalData::m_partitionCellSize`, a tethered camera's slack.
    pub partition_cell: f32,
    /// The view filter, and what its last draw showed.
    filters: ViewFilters,
    pub filter_draw: FilterDraw,
}

impl LogicView {
    /// The view of a map with `grid`, the camera's `m_cameraOffset.z` and
    /// `m_maxHeightAboveGround`, the camera standing at `pose`.
    pub fn new(grid: HeightGrid, offset_z: f32, max_height: f32, pose: ViewPose) -> Self {
        let offset_z = offset_z.max(1.0);
        Self {
            camera: ScriptCamera {
                pos: pose.target,
                angle: pose.yaw,
                ground: pose.ground,
                zoom: (pose.height + pose.ground) / offset_z,
                fx_pitch: pose.fx_pitch,
                offset_z,
                max_height,
                ..ScriptCamera::default()
            },
            grid,
            serial: 0,
            touched: false,
            multiplier_counter: 1,
            music: None,
            partition_cell: 0.0,
            filters: ViewFilters::default(),
            filter_draw: FilterDraw::None,
        }
    }

    /// A client update before the logic's: with a time multiplier only
    /// every few are drawn, and a drawn one moves the camera a frame. The
    /// window's camera, given with the last pose it took, is where the
    /// camera stands when no script moves it. The pose for the window,
    /// counted, when the scripts moved the camera.
    pub fn update(
        &mut self,
        window: Option<(u64, ViewPose)>,
        object_at: &dyn Fn(ObjectId) -> Option<Tracked>,
    ) -> Option<(u64, ViewPose)> {
        let c = &mut self.camera;
        if let Some((serial, pose)) = window {
            if serial == self.serial && !c.busy() && !c.is_locked() && !self.touched {
                c.pos = pose.target;
                c.angle = pose.yaw;
                c.ground = pose.ground;
                c.zoom = (pose.height + pose.ground) / c.offset_z;
                c.fx_pitch = pose.fx_pitch;
            }
        }
        if c.time_multiplier > 1 {
            self.multiplier_counter -= 1;
            if self.multiplier_counter > 1 {
                return None;
            }
            self.multiplier_counter = c.time_multiplier;
        }
        let locked = c.follow_lock(self.partition_cell, object_at);
        let was_busy = c.busy();
        c.step(object_at);
        // Then the draw: its filter, whose motion blur jump looks at its
        // point at the peak.
        let (draw, look) = self.filters.draw();
        self.filter_draw = draw;
        if let Some(to) = look {
            c.apply(&CameraOp::LookAt(to), &self.grid);
        }
        if !(locked || look.is_some() || was_busy || self.touched || c.busy()) {
            return None;
        }
        self.touched = false;
        self.serial += 1;
        Some((
            self.serial,
            ViewPose {
                target: c.pos,
                yaw: c.angle,
                ground: c.ground,
                height: c.offset_z * c.zoom - c.ground,
                fx_pitch: c.fx_pitch,
            },
        ))
    }

    /// `View::xfer`'s load: the camera looks at `pos` at `angle`, and the
    /// window takes the pose at the next update.
    pub fn place(&mut self, pos: [f32; 2], angle: f32) {
        self.camera.pos = pos;
        self.camera.angle = angle;
        self.touched = true;
    }

    /// `getTimeMultiplier`: the logic runs this many frames a drawn one.
    pub fn time_multiplier(&self) -> i32 {
        self.camera.time_multiplier.max(1)
    }
}

impl ScriptView for LogicView {
    fn action(&mut self, action: &ScriptAction, list: &ObjectList, ctx: &NewObjectContext<'_>) {
        if let Some(op) = camera_op(action, list, ctx) {
            self.camera.apply(&op, &self.grid);
            self.touched = true;
        }
        if let Some(op) = filter_op(action, ctx) {
            self.filters.apply(op);
        }
    }

    fn is_time_frozen(&self) -> bool {
        self.camera.freeze_time
    }

    fn is_camera_movement_finished(&self) -> bool {
        self.filters.blur_moves() || !self.camera.busy()
    }

    /// `MilesAudioManager::hasMusicTrackCompleted`: the track plays and
    /// has played through that often.
    fn has_music_track_completed(&self, track: &[u8], times: i32) -> bool {
        self.music
            .as_ref()
            .is_some_and(|(playing, completed)| playing == track && *completed >= times)
    }
}

/// `MilitarySubtitleData`.
#[derive(Debug, Clone)]
struct Caption {
    text: Vec<char>,
    lines: Vec<String>,
    index: usize,
    lifetime: i64,
    block_begin: i64,
    increment_on: i64,
    block_drawn: bool,
    colour: [u8; 4],
}

/// `NamedTimerInfo`.
#[derive(Debug, Clone)]
struct NamedTimer {
    text: String,
    countdown: bool,
}

/// `Int clr = 255*intensity` as the quad's colour channel, truncated. A
/// value outside 0 to 1 (which would spill between the packed diffuse's
/// channels in retail) is held to them.
fn fade_grey(value: f32) -> f32 {
    let clr = (255.0 * value) as i32;
    clr.clamp(0, 255) as f32 / 255.0
}

/// `ScriptEngine`'s fade.
#[derive(Debug, Clone, Copy)]
struct Fade {
    kind: FadeKind,
    frame: i32,
    min: f32,
    max: f32,
    increase: i32,
    hold: i32,
    decrease: i32,
    value: f32,
}

impl Fade {
    /// `updateFades`; false once it is over.
    fn update(&mut self) -> bool {
        self.frame += 1;
        let mut fade = self.frame;
        if fade <= self.increase {
            let factor = self.frame as f32 / self.increase as f32;
            self.value = self.min + factor * (self.max - self.min);
            return true;
        }
        fade -= self.increase;
        if fade <= self.hold {
            self.value = self.max;
            return true;
        }
        fade -= self.hold;
        if fade <= self.decrease {
            let divisor = (self.decrease + 1).max(1);
            let factor = fade as f32 / divisor as f32;
            self.value = self.max + factor * (self.min - self.max);
            return true;
        }
        false
    }
}

/// An in-game popup message.
#[derive(Debug, Clone)]
pub struct Popup {
    pub text: String,
    pub at: [i32; 2],
    pub width: i32,
    pub pause: bool,
}

/// The window's share of what the scripts set.
#[derive(Debug, Clone)]
pub struct ScriptUi {
    /// `TheDisplay->isLetterBoxed`, and when it last changed.
    letterbox: bool,
    letterbox_since: Option<Instant>,
    letterbox_level: f32,
    /// `TheInGameUI->getInputEnabled`.
    pub input_enabled: bool,
    radar_hidden: bool,
    radar_forced: bool,
    caption: Option<Caption>,
    timers: BTreeMap<Vec<u8>, NamedTimer>,
    show_timers: bool,
    /// `!m_superweaponHiddenByScript`.
    show_superweapons: bool,
    fade: Option<Fade>,
    pub popup: Option<Popup>,
}

impl Default for ScriptUi {
    fn default() -> Self {
        Self {
            letterbox: false,
            letterbox_since: None,
            letterbox_level: 0.0,
            input_enabled: true,
            radar_hidden: false,
            radar_forced: false,
            caption: None,
            timers: BTreeMap::new(),
            show_timers: true,
            show_superweapons: true,
            // `newMap`: a fade in from black.
            fade: Some(Fade {
                kind: FadeKind::Multiply,
                frame: 0,
                min: 1.0,
                max: 0.0,
                increase: 0,
                hold: 0,
                decrease: FRAMES_TO_FADE_IN_AT_START,
                value: 0.0,
            }),
            popup: None,
        }
    }
}

/// What applying an event asks of the window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Request {
    /// `InGameUI::message` of the label.
    Message(Vec<u8>),
    /// The input was disabled: deselect everything.
    Deselect,
    /// A typed letter's `MilitarySubtitlesTyping`.
    Typing,
    /// The popup's pause.
    Pause(bool),
}

impl ScriptUi {
    /// Whether the control bar (and the radar on it) is hidden.
    pub fn control_bar_hidden(&self) -> bool {
        self.letterbox
    }

    /// Whether the radar shows: forced on, or not hidden and the player
    /// has one.
    pub fn radar_shown(&self, has_radar: bool) -> bool {
        self.radar_forced || (!self.radar_hidden && has_radar)
    }

    /// An event for logic frame `frame`, `fetch` the game text (with
    /// whether it was found).
    pub fn apply(
        &mut self,
        event: &ScriptEvent,
        frame: u32,
        fetch: &dyn Fn(&[u8]) -> Option<String>,
    ) -> Option<Request> {
        match event {
            // The window's view shakes itself.
            ScriptEvent::Shake { .. } | ScriptEvent::Shaker { .. } => {}
            ScriptEvent::Letterbox(on) => {
                if *on != self.letterbox {
                    self.letterbox = *on;
                    self.letterbox_since = Some(Instant::now());
                }
            }
            ScriptEvent::Input(on) => {
                self.input_enabled = *on;
                if !on {
                    return Some(Request::Deselect);
                }
            }
            ScriptEvent::Caption { label, ms } => {
                self.caption = None;
                if let Some(text) = fetch(label) {
                    self.military_subtitle(&text, *ms, frame);
                }
            }
            ScriptEvent::SpeechSubtitle(label) => {
                if let Some(text) = fetch(label).filter(|t| !t.is_empty() && !t.starts_with('*')) {
                    self.caption = None;
                    self.military_subtitle(&text, SUBTITLE_DURATION, frame);
                }
            }
            ScriptEvent::Message(label) => return Some(Request::Message(label.clone())),
            ScriptEvent::Popup {
                label,
                x,
                y,
                width,
                pause,
            } => {
                let text = fetch(label).unwrap_or_else(|| String::from_utf8_lossy(label).into());
                self.popup = Some(Popup {
                    text,
                    at: [*x, *y],
                    width: *width,
                    pause: *pause,
                });
                if *pause {
                    return Some(Request::Pause(true));
                }
            }
            ScriptEvent::RadarHidden(hidden) => self.radar_hidden = *hidden,
            ScriptEvent::RadarForced(forced) => self.radar_forced = *forced,
            ScriptEvent::Timer {
                counter,
                label,
                countdown,
            } => {
                let text = fetch(label).unwrap_or_default();
                self.timers.insert(
                    counter.clone(),
                    NamedTimer {
                        text,
                        countdown: *countdown,
                    },
                );
            }
            ScriptEvent::HideTimer(counter) => {
                self.timers.remove(counter);
            }
            ScriptEvent::TimerDisplay(show) => self.show_timers = *show,
            ScriptEvent::SuperweaponDisplay(show) => self.show_superweapons = *show,
            ScriptEvent::Fade {
                kind,
                min,
                max,
                increase,
                hold,
                decrease,
            } => {
                let mut fade = Fade {
                    kind: *kind,
                    frame: 0,
                    min: *min,
                    max: *max,
                    increase: *increase,
                    hold: *hold,
                    decrease: *decrease,
                    value: *min,
                };
                let live = if *increase == 0 { fade.update() } else { true };
                self.fade = live.then_some(fade);
            }
        }
        None
    }

    /// `InGameUI::militarySubtitle`.
    fn military_subtitle(&mut self, text: &str, duration_ms: i32, frame: u32) {
        if text.is_empty() || duration_ms <= 0 {
            return;
        }
        let frame = i64::from(frame);
        let lifetime = frame + (30.0 * duration_ms as f32 / 1000.0) as i64;
        self.caption = Some(Caption {
            text: text.chars().collect(),
            lines: vec![String::new()],
            index: 0,
            lifetime,
            block_begin: frame,
            increment_on: frame + (30.0 * CAPTION_DELAY_MS as f32 / 1000.0) as i64,
            block_drawn: true,
            colour: CAPTION_COLOUR,
        });
    }

    /// The script engine's frame start: `updateFades`.
    pub fn begin_frame(&mut self) {
        if let Some(fade) = &mut self.fade {
            if !fade.update() {
                self.fade = None;
            }
        }
    }

    /// After the frame's events: the subtitle types on
    /// (`InGameUI::update`). Whether a letter was typed.
    pub fn end_frame(&mut self, frame: u32) -> bool {
        let Some(c) = &mut self.caption else {
            return false;
        };
        let now = i64::from(frame);
        if c.lifetime < now {
            let amount = ((now - c.lifetime) as f32 * 0.1) as i32;
            let a = i32::from(c.colour[3]);
            if a - amount < 0 {
                self.caption = None;
            } else {
                c.colour[3] = (a - amount) as u8;
            }
            return false;
        }
        if c.block_begin + 9 < now {
            c.block_begin = now;
            c.block_drawn = !c.block_drawn;
        }
        let mut typed = false;
        if c.increment_on < now {
            let ch = c.text.get(c.index).copied().unwrap_or('\0');
            if ch == '\n' {
                if c.lines.len() < MAX_SUBTITLE_LINES {
                    c.lines.push(String::new());
                    c.block_drawn = true;
                    c.increment_on = now + (30.0 * CAPTION_DELAY_MS as f32 / 1000.0) as i64;
                } else {
                    c.index = c.text.len();
                }
            } else {
                if let Some(line) = c.lines.last_mut() {
                    line.push(ch);
                }
                typed = true;
                c.increment_on = now + i64::from(CAPTION_SPEED);
            }
            c.index += 1;
            if c.index >= c.text.len() {
                c.increment_on = c.lifetime + 1;
            }
        }
        typed
    }

    /// The fade over the 3D view (`W3DStatusCircle::render`'s screen
    /// quad): a grey of `Int clr = 255 * value` added to, taken from or
    /// multiplied into the view, or for a saturate drawn twice as
    /// `D3DBLEND_DESTCOLOR` by `D3DBLEND_SRCCOLOR`.
    pub fn draw_fade(&self, frame: &mut HudFrame, w: f32, h: f32) {
        let Some(fade) = self.fade else {
            return;
        };
        let grey = fade_grey(fade.value);
        let (blend, passes) = match fade.kind {
            FadeKind::Add => (Blend::Add, 1),
            FadeKind::Subtract => (Blend::Subtract, 1),
            FadeKind::Saturate => (Blend::Saturate, 2),
            FadeKind::Multiply => (Blend::Multiply, 1),
        };
        frame.set_blend(blend);
        for _ in 0..passes {
            frame.rect(0.0, 0.0, w, h, [grey, grey, grey, 1.0]);
        }
        frame.set_blend(Blend::Alpha);
    }

    /// The subtitle and the named timers (`InGameUI::draw`).
    pub fn draw_text(
        &self,
        frame: &mut HudFrame,
        w: f32,
        h: f32,
        logic_frame: u32,
        counters: &[(Vec<u8>, i32)],
    ) {
        if let Some(c) = &self.caption {
            let x = CAPTION_POSITION[0] * w / 800.0;
            let mut y = CAPTION_POSITION[1] * h / 600.0;
            let rgba = c.colour.map(|v| f32::from(v) / 255.0);
            for line in &c.lines {
                frame.text(x + 1.0, y + 1.0, TEXT_SCALE, line, [0.0, 0.0, 0.0, rgba[3]]);
                frame.text(x, y, TEXT_SCALE, line, rgba);
                y += LINE_HEIGHT;
            }
            if c.block_drawn {
                let line = c.lines.last().map_or("", String::as_str);
                let bx = x + HudFrame::text_width(line, TEXT_SCALE);
                let by = y - LINE_HEIGHT;
                frame.rect(bx, by, LINE_HEIGHT * 0.8, LINE_HEIGHT, rgba);
            }
        }
        if logic_frame == 0 || !self.show_timers {
            return;
        }
        let x = TIMER_POSITION[0] * w;
        let mut y = TIMER_POSITION[1] * h;
        for (name, timer) in &self.timers {
            let left = counters
                .iter()
                .find(|(n, _)| n == name)
                .map_or(0, |(_, v)| *v);
            let ready_secs = (left.max(0) as f32 / 30.0) as i32;
            let line = if timer.countdown {
                format!("{} {}:{:02}", timer.text, ready_secs / 60, ready_secs % 60)
            } else {
                format!("{} {}", timer.text, left)
            };
            // `NamedTimerCountdownNormalColor`; a ready countdown flashes
            // to `NamedTimerCountdownFlashColor`, the same white.
            let colour = [1.0; 4];
            let tw = HudFrame::text_width(&line, TEXT_SCALE);
            frame.text(
                x - tw + 1.0,
                y + 1.0,
                TEXT_SCALE,
                &line,
                [0.0, 0.0, 0.0, 1.0],
            );
            frame.text(x - tw, y, TEXT_SCALE, &line, colour);
            y -= LINE_HEIGHT;
        }
    }

    /// The superweapon countdowns are shown
    /// (`setSuperweaponDisplayEnabledByScript`).
    pub fn show_superweapons(&self) -> bool {
        self.show_superweapons
    }

    /// The popup message: a dark box with the text, until a click.
    pub fn draw_popup(&self, frame: &mut HudFrame, w: f32, h: f32) {
        let Some(p) = &self.popup else {
            return;
        };
        let (sx, sy) = (w / 800.0, h / 600.0);
        let (x, y, width) = (
            p.at[0] as f32 * sx,
            p.at[1] as f32 * sy,
            p.width as f32 * sx,
        );
        let mut lines = Vec::new();
        for paragraph in p.text.split('\n') {
            let mut line = String::new();
            for word in paragraph.split(' ') {
                let next = if line.is_empty() {
                    word.to_owned()
                } else {
                    format!("{line} {word}")
                };
                if HudFrame::text_width(&next, TEXT_SCALE) > width - 16.0 && !line.is_empty() {
                    lines.push(std::mem::replace(&mut line, word.to_owned()));
                } else {
                    line = next;
                }
            }
            lines.push(line);
        }
        let tall = 16.0 + LINE_HEIGHT * lines.len() as f32;
        frame.rect(x, y, width, tall, [0.0, 0.0, 0.0, 0.8]);
        for (k, line) in lines.iter().enumerate() {
            frame.text(
                x + 8.0,
                y + 8.0 + LINE_HEIGHT * k as f32,
                TEXT_SCALE,
                line,
                [1.0; 4],
            );
        }
    }

    /// `renderLetterBox`: the bars fade in over a second; fading out, only
    /// the top one is drawn.
    pub fn draw_letterbox(&mut self, frame: &mut HudFrame, w: f32, h: f32) {
        let since = self
            .letterbox_since
            .map_or(LETTER_BOX_FADE_TIME, |t| t.elapsed().as_secs_f32());
        let bar = (h - 9.0 / 16.0 * w) * 0.5;
        if self.letterbox {
            self.letterbox_level = (since / LETTER_BOX_FADE_TIME).min(1.0);
            let colour = [0.0, 0.0, 0.0, self.letterbox_level];
            frame.rect(0.0, 0.0, w, bar, colour);
            frame.rect(0.0, h - bar, w, bar, colour);
        } else if self.letterbox_level != 0.0 {
            self.letterbox_level = (1.0 - since / LETTER_BOX_FADE_TIME).max(0.0);
            frame.rect(0.0, 0.0, w, bar, [0.0, 0.0, 0.0, self.letterbox_level]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat() -> HeightGrid {
        HeightGrid {
            width: 64,
            height: 64,
            border: 0,
            heights: vec![10.0; 64 * 64],
        }
    }

    fn camera() -> ScriptCamera {
        ScriptCamera {
            zoom: 1.0,
            fx_pitch: 1.0,
            ground: 10.0,
            offset_z: 232.0,
            max_height: 310.0,
            ..ScriptCamera::default()
        }
    }

    #[test]
    fn the_ease_is_linear_without_ease_and_parabolic_with_it() {
        let linear = Ease::default();
        assert_eq!(linear.at(0.25), 0.25);
        assert_eq!(linear.at(1.0), 1.0);
        let eased = Ease::new(0.5, 0.5);
        // Slow at the ends, through the middle at the middle.
        assert!(eased.at(0.1) < 0.1);
        assert!((eased.at(0.5) - 0.5).abs() < 1e-6);
        assert!((eased.at(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn a_move_reaches_its_waypoint_after_its_time() {
        let grid = flat();
        let mut c = camera();
        c.apply(
            &CameraOp::MoveTo {
                to: [300.0, 0.0],
                ms: 1000,
                ease_in: 0.0,
                ease_out: 0.0,
            },
            &grid,
        );
        assert!(c.busy());
        c.step(&|_| None);
        assert!(c.pos[0] > 0.0 && c.pos[0] < 300.0);
        for _ in 0..40 {
            c.step(&|_| None);
        }
        assert!(!c.busy());
        assert_eq!(c.pos, [300.0, 0.0]);
        // `setupWaypointPath` overwrites the one segment's orientation with
        // the angle the camera had: a plain move keeps it.
        assert_eq!(c.angle, 0.0);
    }

    #[test]
    fn a_setup_jumps_at_once_and_looks_at_its_target() {
        let grid = flat();
        let mut c = camera();
        c.apply(
            &CameraOp::Setup {
                at: [100.0, 100.0],
                zoom: 1.0,
                pitch: 0.5,
                look: [100.0, 300.0],
            },
            &grid,
        );
        c.step(&|_| None);
        assert_eq!(c.pos, [100.0, 100.0]);
        // Looking north is the default angle.
        assert!(c.angle.abs() < 1e-4);
        assert_eq!(c.fx_pitch, 0.5);
        assert!((c.zoom - (10.0 + 310.0) / 232.0).abs() < 1e-4);
    }

    #[test]
    fn a_frozen_path_holds_time_until_it_ends_and_sets_its_multiplier() {
        let grid = flat();
        let mut c = camera();
        c.apply(
            &CameraOp::AlongPath {
                points: vec![[0.0, 0.0], [200.0, 0.0], [400.0, 0.0]],
                ms: 1000,
                shutter_ms: 0,
                ease_in: 0.0,
                ease_out: 0.0,
            },
            &grid,
        );
        c.apply(&CameraOp::FreezeTime, &grid);
        c.apply(&CameraOp::FinalTimeMultiplier(4), &grid);
        assert!(c.freeze_time && c.busy());
        let mut frames = 0;
        let mut fastest = 1;
        while c.busy() {
            c.step(&|_| None);
            fastest = fastest.max(c.time_multiplier);
            frames += 1;
        }
        // 1000 ms of 33 ms frames, and the frame past the end.
        assert_eq!(frames, 31);
        assert!(!c.freeze_time);
        assert_eq!(fastest, 4);
        // A multiplier with no movement is set at once.
        c.apply(&CameraOp::FinalTimeMultiplier(2), &grid);
        assert_eq!(c.time_multiplier, 2);
    }

    #[test]
    fn a_rotation_toward_an_object_follows_it_and_holds() {
        let grid = flat();
        let mut c = camera();
        c.apply(
            &CameraOp::RotateTowardObject {
                id: 7,
                at: [0.0, 100.0],
                ms: 330,
                hold_ms: 330,
                ease_in: 0.0,
                ease_out: 0.0,
            },
            &grid,
        );
        c.apply(&CameraOp::FreezeTime, &grid);
        // The object has moved east: the camera turns to it.
        let east = |_| {
            Some(Tracked {
                pos: [100.0, 0.0, 0.0],
                orientation: 0.0,
                flying: false,
            })
        };
        for _ in 0..10 {
            c.step(&east);
        }
        assert!(c.busy());
        assert!((c.angle - angle_toward([0.0, 0.0], [100.0, 0.0]).unwrap()).abs() < 1e-4);
        for _ in 0..10 {
            c.step(&east);
        }
        assert!(!c.busy() && !c.freeze_time);
    }

    #[test]
    fn the_view_moves_the_camera_only_on_drawn_frames_under_a_multiplier() {
        let pose = ViewPose {
            target: [0.0, 0.0],
            yaw: 0.0,
            ground: 10.0,
            height: 222.0,
            fx_pitch: 1.0,
        };
        let mut v = LogicView::new(flat(), 232.0, 310.0, pose);
        // An idle camera gives the window nothing.
        assert_eq!(v.update(Some((0, pose)), &|_| None), None);
        v.camera
            .apply(&CameraOp::TimeMultiplier(3), &v.grid.clone());
        v.camera.apply(
            &CameraOp::MoveTo {
                to: [300.0, 0.0],
                ms: 1000,
                ease_in: 0.0,
                ease_out: 0.0,
            },
            &v.grid.clone(),
        );
        let drawn: Vec<bool> = (0..6)
            .map(|_| v.update(Some((0, pose)), &|_| None).is_some())
            .collect();
        // `timeMultiplierCounter` draws every other frame at 3.
        assert_eq!(drawn, [true, false, true, false, true, false]);
        assert_eq!(v.time_multiplier(), 3);
    }

    #[test]
    fn a_locked_camera_follows_or_is_tethered_to_its_object() {
        let pose = ViewPose {
            target: [0.0, 0.0],
            yaw: 0.0,
            ground: 10.0,
            height: 222.0,
            fx_pitch: 1.0,
        };
        let mut v = LogicView::new(flat(), 232.0, 310.0, pose);
        v.partition_cell = 40.0;
        let grid = v.grid.clone();
        let flyer = |_| {
            Some(Tracked {
                pos: [100.0, 0.0, 30.0],
                orientation: std::f32::consts::PI,
                flying: true,
            })
        };
        // Following: 5% of the way, then 10% of what is left.
        v.camera.apply(
            &CameraOp::Lock {
                id: 1,
                snap: false,
                tether: None,
            },
            &grid,
        );
        let (_, p) = v.update(Some((0, pose)), &flyer).unwrap();
        assert!((p.target[0] - 5.0).abs() < 1e-4, "{:?}", p.target);
        assert_eq!(p.ground, 30.0);
        // The flyer heads west: the camera turns a tenth toward PI / 2.
        assert!((p.yaw - 0.1 * std::f32::consts::FRAC_PI_2).abs() < 1e-5);
        let (_, p) = v.update(None, &flyer).unwrap();
        assert!((p.target[0] - (5.0 + 95.0 * 0.1)).abs() < 1e-3);
        // Tethered with a play of 10: halfway to within a cell, then a
        // tenth of the way a frame.
        v.camera.apply(&CameraOp::Unlock, &grid);
        v.camera.pos = [0.0, 0.0];
        v.camera.apply(
            &CameraOp::Lock {
                id: 1,
                snap: false,
                tether: Some(10.0),
            },
            &grid,
        );
        let (_, p) = v.update(None, &flyer).unwrap();
        let ratio = 1.0 - 1600.0 / 10000.0;
        assert!((p.target[0] - 100.0 * ratio * 0.5).abs() < 1e-3);
        // Snapping lands on it; the object gone, the lock ends.
        v.camera.apply(
            &CameraOp::Lock {
                id: 1,
                snap: true,
                tether: None,
            },
            &grid,
        );
        let (_, p) = v.update(None, &flyer).unwrap();
        assert_eq!(p.target, [100.0, 0.0]);
        assert_eq!(p.yaw, std::f32::consts::FRAC_PI_2);
        assert!(v.update(None, &|_| None).is_none());
        assert!(!v.camera.is_locked());
    }

    #[test]
    fn a_track_has_completed_once_it_played_through_that_often() {
        let pose = ViewPose {
            target: [0.0, 0.0],
            yaw: 0.0,
            ground: 10.0,
            height: 222.0,
            fx_pitch: 1.0,
        };
        let mut v = LogicView::new(flat(), 232.0, 310.0, pose);
        assert!(!v.has_music_track_completed(b"Track", 0));
        v.music = Some((b"Track".to_vec(), 1));
        assert!(v.has_music_track_completed(b"Track", 0));
        assert!(v.has_music_track_completed(b"Track", 1));
        assert!(!v.has_music_track_completed(b"Track", 2));
        assert!(!v.has_music_track_completed(b"Other", 0));
    }

    #[test]
    fn a_new_map_fades_in_from_black() {
        let mut ui = ScriptUi::default();
        ui.begin_frame();
        let first = ui.fade.unwrap().value;
        assert!(first < 0.1);
        for _ in 0..40 {
            ui.begin_frame();
        }
        assert!(ui.fade.is_none());
    }

    #[test]
    fn the_caption_types_a_letter_every_other_frame() {
        let mut ui = ScriptUi::default();
        let text = |_: &[u8]| Some("AB\nC".to_owned());
        ui.apply(
            &ScriptEvent::Caption {
                label: b"MAP:X".to_vec(),
                ms: 5000,
            },
            100,
            &text,
        );
        // The first letter waits for `MilitaryCaptionDelayMS`.
        let typed: Vec<u32> = (101..160).filter(|&f| ui.end_frame(f)).collect();
        // The line break waits the delay again.
        assert_eq!(typed, [123, 125, 150]);
        let c = ui.caption.as_ref().unwrap();
        assert_eq!(c.lines, ["AB", "C"]);
    }
}
