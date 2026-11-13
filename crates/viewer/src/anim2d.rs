// Based on EA's Anim2D.cpp and Drawable.cpp (drawHealing, drawBombed,
// drawEnthusiastic, drawDisabled); see reference/community-Anim2D.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Anim2D`: the animated icons a drawable draws over its health bar (the
//! healing cross or wrench, the sticky and car bombs, the disabled
//! lightning, the enthusiastic markers), each an instance of an
//! `Animation2D.ini` template stepped by `Anim2DCollection::update`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use iron_dunes_logic::object::ObjectId;

use crate::hud::HudFrame;
use crate::icons::Icon;

/// `Anim2DMode`, as `ANIM_2D_MODE_NAMES` indexes it.
const ONCE: usize = 1;
const ONCE_BACKWARDS: usize = 2;
const LOOP: usize = 3;
const LOOP_BACKWARDS: usize = 4;
const PING_PONG: usize = 5;
const PING_PONG_BACKWARDS: usize = 6;

/// `Anim2DTemplate`: its frames' images, the logic frames between
/// updates, the mode and whether instances start on a random frame.
#[derive(Debug, Clone)]
pub struct Template {
    pub name: String,
    pub frames: Vec<Option<Icon>>,
    pub delay: u32,
    pub mode: usize,
    pub random_start: bool,
}

/// One `Anim2D` instance.
#[derive(Debug, Clone)]
pub struct Anim {
    template: Arc<Template>,
    current: u16,
    min: u16,
    max: u16,
    last_update: u32,
    reversed: bool,
    complete: bool,
}

impl Anim {
    /// `Anim2D::Anim2D`: a random or the reset frame, then the whole range;
    /// the last update frame is left at 0, so the first collection update
    /// steps it at once. (`reset` runs before the range is set and reads a
    /// zero minimum.)
    pub fn new(template: Arc<Template>, random: impl FnOnce(i64, i64) -> i64) -> Anim {
        let frames = template.frames.len().max(1) as u16;
        let mut anim = Anim {
            template,
            current: 0,
            min: 0,
            max: 0,
            last_update: 0,
            reversed: false,
            complete: false,
        };
        if anim.template.random_start {
            anim.current = random(0, i64::from(frames) - 1) as u16;
        } else {
            anim.reset(0);
        }
        anim.min = 0;
        anim.max = frames - 1;
        anim.last_update = 0;
        anim
    }

    #[cfg(test)]
    pub fn current(&self) -> u16 {
        self.current
    }

    pub fn frame_count(&self) -> u16 {
        self.template.frames.len() as u16
    }

    /// `setCurrentFrame`: the frame, and the logic frame it was set on.
    fn set_current(&mut self, frame: u16, now: u32) {
        self.current = frame;
        self.last_update = now;
    }

    pub fn set_min(&mut self, frame: u16) {
        self.min = frame;
    }

    /// `Anim2D::reset`: the first frame of the mode's direction.
    pub fn reset(&mut self, now: u32) {
        match self.template.mode {
            ONCE | LOOP | PING_PONG => self.set_current(self.min, now),
            ONCE_BACKWARDS | LOOP_BACKWARDS | PING_PONG_BACKWARDS => {
                self.set_current(self.max, now)
            }
            _ => {}
        }
    }

    /// `Anim2D::tryNextFrame` on logic frame `now`.
    pub fn try_next_frame(&mut self, now: u32) {
        if now.wrapping_sub(self.last_update) < self.template.delay {
            return;
        }
        let (c, min, max) = (self.current, self.min, self.max);
        match self.template.mode {
            ONCE => {
                if c < max {
                    self.set_current(c + 1, now);
                } else {
                    self.complete = true;
                }
            }
            ONCE_BACKWARDS => {
                if c > min {
                    self.set_current(c - 1, now);
                } else {
                    self.complete = true;
                }
            }
            LOOP => {
                let next = if c == max { min } else { c.wrapping_add(1) };
                self.set_current(next, now);
            }
            LOOP_BACKWARDS => {
                let next = if c > min { c - 1 } else { max };
                self.set_current(next, now);
            }
            PING_PONG | PING_PONG_BACKWARDS => {
                if self.reversed {
                    if c == min {
                        self.set_current(c.wrapping_add(1), now);
                        self.reversed = false;
                    } else {
                        self.set_current(c.wrapping_sub(1), now);
                    }
                } else if c == max {
                    self.set_current(c.wrapping_sub(1), now);
                    self.reversed = true;
                } else {
                    self.set_current(c.wrapping_add(1), now);
                }
            }
            _ => {}
        }
    }

    /// The current frame's image, if the template has one there.
    pub fn frame(&self) -> Option<&Icon> {
        self.template
            .frames
            .get(usize::from(self.current))?
            .as_ref()
    }

    /// `getCurrentFrameWidth` and `Height`: 0 without an image.
    pub fn frame_size(&self) -> [i32; 2] {
        self.frame()
            .map_or([0, 0], |f| [f.size[0] as i32, f.size[1] as i32])
    }

    /// `Anim2D::draw(x, y, width, height)` at full alpha.
    pub fn draw(&self, frame: &mut HudFrame, x: i32, y: i32, w: i32, h: i32) {
        if let Some(icon) = self.frame() {
            frame.image(
                &icon.image,
                x as f32,
                y as f32,
                w as f32,
                h as f32,
                [1.0; 4],
            );
        }
    }
}

/// `DrawableIconType`s with an `Anim2D`, named as `TheDrawableIconNames`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Kind {
    DefaultHeal,
    StructureHeal,
    VehicleHeal,
    BombTimed,
    BombRemote,
    Disabled,
    Enthusiastic,
    Subliminal,
    CarBomb,
}

impl Kind {
    pub const ALL: [Kind; 9] = [
        Kind::DefaultHeal,
        Kind::StructureHeal,
        Kind::VehicleHeal,
        Kind::BombTimed,
        Kind::BombRemote,
        Kind::Disabled,
        Kind::Enthusiastic,
        Kind::Subliminal,
        Kind::CarBomb,
    ];

    pub fn template_name(self) -> &'static str {
        match self {
            Kind::DefaultHeal => "DefaultHeal",
            Kind::StructureHeal => "StructureHeal",
            Kind::VehicleHeal => "VehicleHeal",
            Kind::BombTimed => "BombTimed",
            Kind::BombRemote => "BombRemote",
            Kind::Disabled => "Disabled",
            Kind::Enthusiastic => "Enthusiastic",
            Kind::Subliminal => "Subliminal",
            Kind::CarBomb => "CarBomb",
        }
    }
}

/// The icon templates, by kind (`s_animationTemplates`).
#[derive(Debug, Clone, Default)]
pub struct Library {
    pub templates: HashMap<Kind, Arc<Template>>,
}

impl Library {
    pub fn new(templates: Vec<Template>) -> Library {
        let mut by_kind = HashMap::new();
        for kind in Kind::ALL {
            // `Anim2DCollection::findTemplate`: an exact name.
            if let Some(t) = templates.iter().find(|t| t.name == kind.template_name()) {
                by_kind.insert(kind, Arc::new(t.clone()));
            }
        }
        Library { templates: by_kind }
    }
}

/// What `drawHealing` .. `drawDisabled` read from the object, gathered by
/// the logic thread.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Conditions {
    /// `KINDOF_STRUCTURE`, `KINDOF_VEHICLE` and `KINDOF_HUGE_VEHICLE`,
    /// which pick the healing icon and size the enthusiastic one.
    pub structure: bool,
    pub vehicle: bool,
    pub huge_vehicle: bool,
    /// `KINDOF_NO_HEAL_ICON` or `OBJECT_STATUS_SOLD`: the healing icon is
    /// left alone.
    pub no_heal_icon: bool,
    /// Healing done in the last `HEALING_ICON_DISPLAY_TIME` while hurt.
    pub healing: bool,
    /// `WEAPONSET_CARBOMB` on an object the human controls.
    pub car_bomb: bool,
    /// The `StickyBombUpdate` with a live target: its `m_dieFrame`
    /// (0 for a remote charge).
    pub sticky_bomb: Option<u32>,
    /// `ENTHUSIASTIC`, and whether `SUBLIMINAL` too.
    pub enthusiastic: Option<bool>,
    /// Hacked, paralyzed, EMPed, subdued or underpowered.
    pub disabled: bool,
}

/// `HEALING_ICON_DISPLAY_TIME`: three seconds of frames.
pub const HEALING_ICON_DISPLAY_TIME: u32 = 90;

/// `drawHealing`'s test: hurt, past the first frames, healed recently.
pub fn healing_shown(health: f32, max_health: f32, now: u32, last_healing: u32) -> bool {
    health != max_health
        && now > HEALING_ICON_DISPLAY_TIME
        && now.wrapping_sub(last_healing) <= HEALING_ICON_DISPLAY_TIME
}

/// `REAL_TO_INT(barWidth * share)` wide and the frame's height scaled with
/// it.
fn scaled_to_bar(bar_width: i32, share: f32, natural: [i32; 2]) -> [i32; 2] {
    let size = (bar_width as f32 * share) as i32;
    if natural[0] == 0 {
        return [size, 0];
    }
    let h = ((size as f32 / natural[0] as f32) * natural[1] as f32) as i32;
    [size, h]
}

/// Where `drawBombed` puts a bomb icon of `size` over `region`.
fn bomb_at(region: [i32; 4], size: [i32; 2]) -> [i32; 2] {
    let [lo_x, lo_y, hi_x, hi_y] = region;
    let (bar_w, bar_h) = (hi_x - lo_x, hi_y - lo_y);
    [
        (lo_x as f32 + bar_w as f32 * 0.5 - size[0] as f32 * 0.5) as i32,
        (lo_y as f32 + bar_h as f32 * 0.5) as i32 + 5,
    ]
}

/// Every drawable's icon instances (`DrawableIconInfo::m_icon` and
/// `m_keepTillFrame`), owned by the client.
#[derive(Debug, Default)]
pub struct Icons {
    anims: HashMap<(ObjectId, Kind), Anim>,
    keep_till: HashMap<(ObjectId, Kind), u32>,
    rng: u64,
}

impl Icons {
    /// `Anim2DCollection::update`: step every instance.
    pub fn update(&mut self, now: u32) {
        for anim in self.anims.values_mut() {
            anim.try_next_frame(now);
        }
    }

    /// Drops the instances of drawables no longer drawn.
    pub fn retain(&mut self, alive: &HashSet<ObjectId>) {
        self.anims.retain(|(id, _), _| alive.contains(id));
        self.keep_till.retain(|(id, _), _| alive.contains(id));
    }

    fn kill(&mut self, id: ObjectId, kind: Kind) {
        self.anims.remove(&(id, kind));
    }

    /// The instance, made from its template when missing; `None` without
    /// a template.
    fn make(&mut self, library: &Library, id: ObjectId, kind: Kind) -> Option<&mut Anim> {
        let rng = &mut self.rng;
        match self.anims.entry((id, kind)) {
            std::collections::hash_map::Entry::Occupied(e) => Some(e.into_mut()),
            std::collections::hash_map::Entry::Vacant(e) => {
                let template = library.templates.get(&kind)?.clone();
                Some(e.insert(Anim::new(template, |lo, hi| random_int(rng, lo, hi))))
            }
        }
    }

    /// `drawHealing`, `drawBombed`, `drawEnthusiastic` and `drawDisabled`
    /// for one living drawable, in that order; `region` is its
    /// `computeHealthRegion`.
    pub fn draw_object(
        &mut self,
        frame: &mut HudFrame,
        library: &Library,
        id: ObjectId,
        c: &Conditions,
        region: Option<[i32; 4]>,
        now: u32,
    ) {
        self.draw_healing(frame, library, id, c, region);
        self.draw_bombed(frame, library, id, c, region, now);
        self.draw_enthusiastic(frame, library, id, c, region);
        self.draw_disabled(frame, library, id, c, region);
    }

    fn draw_healing(
        &mut self,
        frame: &mut HudFrame,
        library: &Library,
        id: ObjectId,
        c: &Conditions,
        region: Option<[i32; 4]>,
    ) {
        if c.no_heal_icon {
            return;
        }
        let kind = if c.structure {
            Kind::StructureHeal
        } else if c.vehicle {
            Kind::VehicleHeal
        } else {
            Kind::DefaultHeal
        };
        if !c.healing {
            self.kill(id, kind);
            return;
        }
        let Some(region) = region else {
            return;
        };
        let Some(anim) = self.make(library, id, kind) else {
            return;
        };
        // At the frame's own size (`SCALE_ICONS_WITH_ZOOM_ML` is off).
        let [fw, fh] = anim.frame_size();
        let bar_w = region[2] - region[0];
        let x = (region[0] as f32 + bar_w as f32 * 0.75 - fw as f32 * 0.5) as i32;
        let y = region[1] - fh;
        anim.draw(frame, x, y, fw, fh);
    }

    fn draw_bombed(
        &mut self,
        frame: &mut HudFrame,
        library: &Library,
        id: ObjectId,
        c: &Conditions,
        region: Option<[i32; 4]>,
        now: u32,
    ) {
        if c.car_bomb {
            if let Some(anim) = self.make(library, id, Kind::CarBomb) {
                if let Some(region) = region {
                    let size = scaled_to_bar(region[2] - region[0], 0.5, anim.frame_size());
                    let [x, y] = bomb_at(region, size);
                    anim.draw(frame, x, y, size[0], size[1]);
                }
            }
        } else {
            self.kill(id, Kind::CarBomb);
        }
        if let Some(die_frame) = c.sticky_bomb {
            if die_frame > 0 {
                if !self.anims.contains_key(&(id, Kind::BombTimed)) {
                    self.anims.remove(&(id, Kind::BombRemote));
                    let _ = self.make(library, id, Kind::BombRemote);
                    if let Some(timed) = self.make(library, id, Kind::BombTimed) {
                        // The counter runs from `N` seconds down: start
                        // `seconds` from its end.
                        let left = die_frame.wrapping_sub(now) as f32 * (1.0 / 30.0);
                        let frames = u32::from(timed.frame_count());
                        let seconds = (left.ceil() as u32).min(frames.saturating_sub(1));
                        timed.set_min((frames - seconds - 1) as u16);
                        timed.reset(now);
                    }
                }
                if let (Some(region), Some(timed)) =
                    (region, self.anims.get(&(id, Kind::BombTimed)))
                {
                    let size = scaled_to_bar(region[2] - region[0], 0.65, timed.frame_size());
                    let [x, y] = bomb_at(region, size);
                    if let Some(remote) = self.anims.get(&(id, Kind::BombRemote)) {
                        remote.draw(frame, x, y, size[0], size[1]);
                    }
                    self.keep_till.insert((id, Kind::BombRemote), now + 1);
                    if let Some(timed) = self.anims.get(&(id, Kind::BombTimed)) {
                        timed.draw(frame, x, y, size[0], size[1]);
                    }
                    self.keep_till.insert((id, Kind::BombTimed), now + 1);
                }
            } else if let Some(remote) = self.make(library, id, Kind::BombRemote) {
                if let Some(region) = region {
                    let size = scaled_to_bar(region[2] - region[0], 0.65, remote.frame_size());
                    let [x, y] = bomb_at(region, size);
                    remote.draw(frame, x, y, size[0], size[1]);
                    self.keep_till.insert((id, Kind::BombRemote), now + 1);
                }
            }
        }
        for kind in [Kind::BombTimed, Kind::BombRemote] {
            if self.keep_till.get(&(id, kind)).copied().unwrap_or(0) <= now {
                self.kill(id, kind);
            }
        }
    }

    fn draw_enthusiastic(
        &mut self,
        frame: &mut HudFrame,
        library: &Library,
        id: ObjectId,
        c: &Conditions,
        region: Option<[i32; 4]>,
    ) {
        let (Some(subliminal), Some(region)) = (c.enthusiastic, region) else {
            self.kill(id, Kind::Enthusiastic);
            self.kill(id, Kind::Subliminal);
            return;
        };
        let kind = if subliminal {
            Kind::Subliminal
        } else {
            Kind::Enthusiastic
        };
        let Some(anim) = self.make(library, id, kind) else {
            return;
        };
        let scale = if c.structure || c.huge_vehicle {
            1.0f32
        } else if c.vehicle {
            0.75
        } else {
            0.5
        };
        let [nw, nh] = anim.frame_size();
        let (fw, fh) = ((nw as f32 * scale) as i32, (nh as f32 * scale) as i32);
        let bar_w = region[2] - region[0];
        let x = (region[0] as f32 + bar_w as f32 * 0.25 - fw as f32 * 0.5) as i32;
        let y = (f64::from(region[3]) + f64::from(fh) * 0.25) as i32;
        anim.draw(frame, x, y, fw, fh);
    }

    fn draw_disabled(
        &mut self,
        frame: &mut HudFrame,
        library: &Library,
        id: ObjectId,
        c: &Conditions,
        region: Option<[i32; 4]>,
    ) {
        if !c.disabled {
            self.kill(id, Kind::Disabled);
            return;
        }
        let Some(anim) = self.make(library, id, Kind::Disabled) else {
            return;
        };
        if let Some(region) = region {
            let bar_h = region[3] - region[1];
            let [fw, fh] = anim.frame_size();
            anim.draw(frame, region[0], region[3] - (fh + bar_h), fw, fh);
        }
    }

    #[cfg(test)]
    fn get(&self, id: ObjectId, kind: Kind) -> Option<&Anim> {
        self.anims.get(&(id, kind))
    }
}

/// `GameClientRandomValue(lo, hi)` from the client's own generator.
fn random_int(state: &mut u64, lo: i64, hi: i64) -> i64 {
    *state = state
        .wrapping_mul(6_364_136_223_846_793_005)
        .wrapping_add(1_442_695_040_888_963_407);
    if hi <= lo {
        return lo;
    }
    lo + ((*state >> 33) % (hi - lo + 1) as u64) as i64
}

#[cfg(test)]
mod tests {
    use super::*;

    fn template(frames: usize, mode: usize, delay: u32, random_start: bool) -> Arc<Template> {
        Arc::new(Template {
            name: "T".into(),
            frames: vec![None; frames],
            delay,
            mode,
            random_start,
        })
    }

    fn run(anim: &mut Anim, frames: std::ops::RangeInclusive<u32>) -> Vec<u16> {
        frames
            .map(|now| {
                anim.try_next_frame(now);
                anim.current()
            })
            .collect()
    }

    #[test]
    fn a_loop_steps_once_per_delay_and_wraps() {
        let mut anim = Anim::new(template(3, LOOP, 2, false), |_, _| 0);
        // The first update steps at once (the last update frame is 0).
        assert_eq!(run(&mut anim, 2..=9), [1, 1, 2, 2, 0, 0, 1, 1]);
    }

    #[test]
    fn ping_pong_turns_at_both_ends() {
        let mut anim = Anim::new(template(3, PING_PONG, 1, false), |_, _| 0);
        assert_eq!(run(&mut anim, 1..=7), [1, 2, 1, 0, 1, 2, 1]);
    }

    #[test]
    fn once_stops_at_the_end_and_backwards_starts_there() {
        let mut anim = Anim::new(template(3, ONCE, 1, false), |_, _| 0);
        assert_eq!(run(&mut anim, 1..=4), [1, 2, 2, 2]);
        assert!(anim.complete);
        // `reset` runs before the range is set, so a backwards loop starts
        // on frame 0 and wraps to the end at once.
        let mut anim = Anim::new(template(3, LOOP_BACKWARDS, 1, false), |_, _| 0);
        assert_eq!(anim.current(), 0);
        assert_eq!(run(&mut anim, 1..=3), [2, 1, 0]);
    }

    #[test]
    fn a_random_start_takes_the_client_random_frame() {
        let anim = Anim::new(template(16, LOOP, 1, true), |lo, hi| {
            assert_eq!((lo, hi), (0, 15));
            7
        });
        assert_eq!(anim.current(), 7);
    }

    #[test]
    fn the_healing_icon_waits_out_the_opening_frames() {
        assert!(healing_shown(50.0, 100.0, 200, 150));
        assert!(!healing_shown(100.0, 100.0, 200, 150));
        assert!(!healing_shown(50.0, 100.0, 200, 100));
        assert!(!healing_shown(50.0, 100.0, 90, 80));
        // Never healed: the timestamp starts at `0xffffffff`.
        assert!(!healing_shown(50.0, 100.0, 200, u32::MAX));
    }

    #[test]
    fn a_timed_bomb_counts_down_from_the_seconds_left() {
        let library = Library::new(vec![
            Template {
                name: "BombTimed".into(),
                frames: vec![None; 21],
                delay: 30,
                mode: ONCE,
                random_start: false,
            },
            Template {
                name: "BombRemote".into(),
                frames: vec![None; 2],
                delay: 30,
                mode: LOOP,
                random_start: false,
            },
        ]);
        let mut icons = Icons::default();
        let id = 7;
        let c = Conditions {
            sticky_bomb: Some(1000 + 290),
            ..Conditions::default()
        };
        let mut frame = HudFrame::new(800.0, 600.0, false);
        icons.draw_object(&mut frame, &library, id, &c, Some([0, 0, 20, 3]), 1000);
        // 9.67 seconds left round up to 10: frame 21 - 10 - 1, set on this
        // frame.
        let timed = icons.get(id, Kind::BombTimed).unwrap();
        assert_eq!(timed.current(), 10);
        icons.update(1029);
        assert_eq!(icons.get(id, Kind::BombTimed).unwrap().current(), 10);
        icons.update(1030);
        assert_eq!(icons.get(id, Kind::BombTimed).unwrap().current(), 11);
        // Off screen, both bomb icons go.
        icons.draw_object(&mut frame, &library, id, &c, None, 1031);
        assert!(icons.get(id, Kind::BombTimed).is_none());
        assert!(icons.get(id, Kind::BombRemote).is_none());
    }

    #[test]
    fn bomb_icons_scale_to_the_bar_and_sit_under_it() {
        let size = scaled_to_bar(40, 0.65, [32, 16]);
        assert_eq!(size, [26, 13]);
        assert_eq!(bomb_at([100, 50, 140, 53], size), [107, 51 + 5]);
    }
}
