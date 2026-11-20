//! `InGameUI`'s superweapon countdowns: every player's public special
//! power timers, top right (`InGameUI::postDraw`).
//!
//! Retail keeps `m_superweapons`, one map per player from the power's name
//! to the `SuperweaponInfo`s in the order they were added, fed by the logic:
//! `SpecialPowerModule`'s constructor (an unpaused shared power),
//! `onSpecialPowerCreation` (`SpecialPowerCreate`'s build completion and
//! `Player::addScience`), `objectChangedTeam` (moved to the new owner, or
//! a pre-built structure on frame 0) and the module's destructor. The
//! viewer sees the logic once a frame, so it adds an entry the first frame
//! its object meets one of those conditions and drops it with the object.
//!
//! Not ported: `NAMED_HIDE_SPECIAL_POWER_DISPLAY` and its show
//! (`hideObjectSuperweaponDisplayByScript`), and the save game's copy of
//! the list.

use crate::hud::HudFrame;
use oxide_hour_data::science::SCIENCE_INVALID;
use oxide_hour_data::special_power::SPECIAL_POWER_NAMES;
use oxide_hour_data::thing::KIND_OF_NAMES;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};

/// `SuperweaponCountdownPosition` (InGameUI.ini), a fraction of the screen.
const POSITION: [f32; 2] = [0.90, 0.01];
/// `SuperweaponCountdownFlashDuration` (500 ms) in frames
/// (`parseDurationReal`).
const FLASH_FRAMES: u32 = 15;
/// `SuperweaponCountdownFlashColor`.
const FLASH_COLOUR: [f32; 4] = [1.0, 1.0, 1.0, 1.0];
/// `SuperweaponCountdownNormalPointSize` and `ReadyPointSize`: Arial 10,
/// through `adjustFontSize`.
const POINTS: u32 = 10;
/// Without the font atlas: the text scale and line height.
const TEXT_SCALE: f32 = 1.5;
const LINE_HEIGHT: f32 = 14.0;
/// `LOGICFRAMES_PER_SECOND`.
const LOGIC_FPS: u32 = 30;

/// One `SuperweaponInfo`.
#[derive(Debug, Clone)]
struct Info {
    player: usize,
    power: Vec<u8>,
    id: ObjectId,
    /// `m_timestamp`: the seconds shown, -1 before the first draw.
    timestamp: i64,
    /// `m_ready`.
    ready: bool,
    /// The font is the ready one (`setFont`), bold.
    bold: bool,
    /// `m_hiddenByScience`: set when added, never cleared.
    hidden_by_science: bool,
    /// `m_evaReadyPlayed`.
    eva_ready_played: bool,
}

/// A line to draw.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// `GUI:<power>`'s text and `": "`.
    pub name: String,
    pub time: String,
    pub colour: [f32; 4],
    pub bold: bool,
}

/// Who an EVA "superweapon ready" line is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadyOwner {
    Own,
    Ally,
    Enemy,
}

/// `InGameUI`'s superweapon state.
#[derive(Debug, Default)]
pub struct Superweapons {
    infos: Vec<Info>,
    /// `m_superweaponLastFlashFrame` and `m_superweaponUsedFlashColor`.
    last_flash_frame: u32,
    used_flash_colour: bool,
}

/// The rows of a frame and the EVA lines it raised (the power's
/// `SpecialPowerType` name and whose it is).
#[derive(Debug, Default)]
pub struct Frame {
    pub rows: Vec<Row>,
    pub ready: Vec<(&'static str, ReadyOwner)>,
}

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

impl Superweapons {
    pub fn new() -> Self {
        Self {
            used_flash_colour: true,
            ..Self::default()
        }
    }

    /// Brings the list up to date with the logic, then lays out the lines
    /// as `postDraw` would draw them ([`draw`] cuts them at the margin).
    /// `fetch` is `TheGameText->fetch`; `relationship(owner)` is the local
    /// player's to `owner`.
    pub fn update(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fetch: &dyn Fn(&[u8]) -> String,
        relationship: &dyn Fn(usize, usize) -> ReadyOwner,
    ) -> Frame {
        self.track(list, ctx);
        self.layout(list, ctx, fetch, relationship)
    }

    fn track(&mut self, list: &ObjectList, ctx: &NewObjectContext<'_>) {
        let structure = kind_bit("STRUCTURE");
        let command_center = kind_bit("COMMANDCENTER");
        let now = ctx.frame;
        // The destructor: gone with the object.
        self.infos.retain(|i| list.find(i.id).is_some());
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            let template = &ctx.things.templates[o.template];
            if template.kind_of & structure == 0 {
                continue;
            }
            let player = owner(ctx, o.team);
            let Some(p) = ctx.players.players.get(player) else {
                continue;
            };
            let built = o.status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0;
            let creates = template
                .behavior_modules
                .iter()
                .any(|n| n.name == b"SpecialPowerCreate");
            for m in &o.modules {
                let ModuleState::SpecialPower(timer) = &m.state else {
                    continue;
                };
                let Some(power) = ctx.special_powers.find(&timer.power) else {
                    continue;
                };
                if !power.public_timer {
                    continue;
                }
                if let Some(i) = self
                    .infos
                    .iter()
                    .position(|i| i.id == o.id && i.power == power.name)
                {
                    // `objectChangedTeam`: removed and added again.
                    if self.infos[i].player != player {
                        self.infos.remove(i);
                    } else {
                        continue;
                    }
                } else {
                    let science = power.required_science != SCIENCE_INVALID
                        && p.has_science(power.required_science);
                    let added = (power.shared_synced_timer && timer.paused_count == 0)
                        || (creates && built)
                        || science
                        || (now == 0 && built && template.kind_of & command_center == 0);
                    if !added {
                        continue;
                    }
                }
                self.infos.push(Info {
                    player,
                    power: power.name.clone(),
                    id: o.id,
                    timestamp: -1,
                    ready: false,
                    bold: false,
                    hidden_by_science: power.required_science != SCIENCE_INVALID
                        && !p.has_science(power.required_science),
                    eva_ready_played: false,
                });
            }
        }
    }

    fn layout(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fetch: &dyn Fn(&[u8]) -> String,
        relationship: &dyn Fn(usize, usize) -> ReadyOwner,
    ) -> Frame {
        let mut out = Frame::default();
        let now = ctx.frame;
        if now == 0 {
            return out;
        }
        // Each player's map, by power name (`std::map<AsciiString>`), each
        // list in the order it was added.
        let mut order: Vec<usize> = (0..self.infos.len()).collect();
        order.sort_by(|&a, &b| {
            let (a, b) = (&self.infos[a], &self.infos[b]);
            a.player.cmp(&b.player).then_with(|| a.power.cmp(&b.power))
        });
        let mut drawn_shared: Option<(usize, Vec<u8>)> = None;
        for k in order {
            let info = &self.infos[k];
            if info.hidden_by_science {
                continue;
            }
            if drawn_shared
                .as_ref()
                .is_some_and(|(p, name)| *p == info.player && *name == info.power)
            {
                continue;
            }
            let Some(index) = list.find(info.id) else {
                continue;
            };
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
                continue;
            }
            let Some((timer, power)) = o.modules.iter().find_map(|m| match &m.state {
                ModuleState::SpecialPower(t) if t.power == info.power => {
                    ctx.special_powers.find(&t.power).map(|p| (t, p))
                }
                _ => None,
            }) else {
                continue;
            };
            let player = ctx.players.players.get(owner(ctx, o.team));
            let (is_ready, ready_frame) =
                timer.public_timer(power, player, o.disabled_mask != 0, now);
            let ready_secs = if ready_frame < now {
                0
            } else {
                i64::from((ready_frame - now) / LOGIC_FPS)
            };
            let info = &mut self.infos[k];
            if is_ready && !info.eva_ready_played {
                let kind = SPECIAL_POWER_NAMES
                    .get(power.power_type)
                    .copied()
                    .unwrap_or("");
                out.ready.push((kind, relationship(info.player, o.team)));
                info.eva_ready_played = true;
            } else if !is_ready {
                info.eva_ready_played = false;
            }
            {
                if ready_secs != info.timestamp || is_ready != info.ready {
                    if is_ready {
                        info.bold = true;
                    } else if info.timestamp == 0 {
                        info.bold = false;
                    }
                    info.ready = is_ready;
                    info.timestamp = ready_secs;
                }
                let colour = player.map_or([1.0; 4], |p| argb(p.color));
                let flash = if is_ready {
                    if now >= self.last_flash_frame + FLASH_FRAMES {
                        self.used_flash_colour = !self.used_flash_colour;
                        self.last_flash_frame = now;
                    }
                    !self.used_flash_colour
                } else {
                    false
                };
                let mut label = b"GUI:".to_vec();
                label.extend_from_slice(&info.power);
                let secs = info.timestamp.max(0);
                out.rows.push(Row {
                    name: format!("{}: ", fetch(&label)),
                    time: format!("{}:{:02}", secs / 60, secs % 60),
                    colour: if flash { FLASH_COLOUR } else { colour },
                    bold: info.bold,
                });
            }
            if power.shared_synced_timer {
                drawn_shared = Some((info.player, info.power.clone()));
            }
        }
        out
    }
}

fn owner(ctx: &NewObjectContext<'_>, team: usize) -> usize {
    let team = &ctx.teams.teams[team];
    ctx.teams.prototypes[team.prototype].owner
}

fn argb(c: u32) -> [f32; 4] {
    [
        ((c >> 16) & 0xff) as f32 / 255.0,
        ((c >> 8) & 0xff) as f32 / 255.0,
        (c & 0xff) as f32 / 255.0,
        1.0,
    ]
}

/// `SuperweaponInfo::drawName` (right-aligned to the position) and
/// `drawTime` (from it), each with its black drop shadow. A line that
/// would start below 82% of the view is a flashing-colour `...` in the
/// ready font, and nothing follows it.
///
/// The position is whole pixels (`(Int)` of the fractions), a string's
/// cell top at it (its capitals the face's ascent less their height
/// below), and each line the font's height (`getHeight`) below the last.
pub fn draw(frame: &mut HudFrame, rows: &[Row], w: f32, h: f32) {
    let x = (POSITION[0] * w).trunc();
    let mut y = (POSITION[1] * h).trunc();
    let bottom = h * 0.82;
    let scale = crate::font::adjusted_point_scale(POINTS, w);
    let (cap_down, line_height) = match crate::font::atlas().and_then(|a| a.face_for(7.0 * scale)) {
        Some((face, _)) => (face.ascent - face.cap, face.height),
        None => (0.0, LINE_HEIGHT),
    };
    let scale = if crate::font::atlas().is_some() {
        scale
    } else {
        TEXT_SCALE
    };
    for row in rows {
        let ellipsis = Row {
            name: String::new(),
            time: "...".to_owned(),
            colour: FLASH_COLOUR,
            bold: true,
        };
        let past = y >= bottom;
        let ty = y + cap_down;
        let row = if past { &ellipsis } else { row };
        let name_x = x - HudFrame::text_width(&row.name, scale).round();
        let shadow = [0.0, 0.0, 0.0, 1.0];
        let strokes: &[f32] = if row.bold { &[0.0, 1.0] } else { &[0.0] };
        for &dx in strokes {
            if !row.name.is_empty() {
                frame.text(name_x + dx + 1.0, ty + 1.0, scale, &row.name, shadow);
            }
            frame.text(x + dx + 1.0, ty + 1.0, scale, &row.time, shadow);
        }
        for &dx in strokes {
            if !row.name.is_empty() {
                frame.text(name_x + dx, ty, scale, &row.name, row.colour);
            }
            frame.text(x + dx, ty, scale, &row.time, row.colour);
        }
        if past {
            break;
        }
        y += line_height;
    }
}

/// The `EVA_SuperweaponReady_*` message `postDraw` sets for a power type
/// that has one.
pub fn ready_message(kind: &str, whose: ReadyOwner) -> Option<&'static str> {
    let weapon = match kind {
        "SPECIAL_PARTICLE_UPLINK_CANNON"
        | "SUPW_SPECIAL_PARTICLE_UPLINK_CANNON"
        | "LAZR_SPECIAL_PARTICLE_UPLINK_CANNON" => 0,
        "SPECIAL_NEUTRON_MISSILE"
        | "NUKE_SPECIAL_NEUTRON_MISSILE"
        | "SUPW_SPECIAL_NEUTRON_MISSILE" => 1,
        "SPECIAL_SCUD_STORM" => 2,
        _ => return None,
    };
    const NAMES: [[&str; 3]; 3] = [
        [
            "SUPERWEAPONREADY_OWN_PARTICLECANNON",
            "SUPERWEAPONREADY_OWN_NUKE",
            "SUPERWEAPONREADY_OWN_SCUDSTORM",
        ],
        [
            "SUPERWEAPONREADY_ALLY_PARTICLECANNON",
            "SUPERWEAPONREADY_ALLY_NUKE",
            "SUPERWEAPONREADY_ALLY_SCUDSTORM",
        ],
        [
            "SUPERWEAPONREADY_ENEMY_PARTICLECANNON",
            "SUPERWEAPONREADY_ENEMY_NUKE",
            "SUPERWEAPONREADY_ENEMY_SCUDSTORM",
        ],
    ];
    let row = match whose {
        ReadyOwner::Own => 0,
        ReadyOwner::Ally => 1,
        ReadyOwner::Enemy => 2,
    };
    Some(NAMES[row][weapon])
}
