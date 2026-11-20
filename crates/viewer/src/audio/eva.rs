//! EVA, the voice of the local player's side (`Eva.cpp`), and the other
//! client sounds that the logic's events trigger for the local player.
//!
//! [`Eva`] is the scheduler: `Eva::update` asks each message's
//! `shouldPlay` function (low power, else the flag `setShouldPlay` raised
//! this frame), queues a check per message that has none, and
//! `processPlayingMessages` speaks the highest-priority check that has not
//! played once the last speech has finished.
//!
//! [`Watch`] raises the flags from the logic's state, where retail's logic
//! calls `TheEva->setShouldPlay`:
//! - `Object::onDie`: a locally viewed victory structure lost
//!   (`BUILDINGLOST`) or infantry or vehicle lost (`UNITLOST`), unless the
//!   death was self-inflicted;
//! - `Object::attemptDamage` then `Radar::tryUnderAttackEvent`: damage to
//!   a locally controlled object on the radar, past the radar's 10 second
//!   suppression, sounds the radar's under-attack sound and, for a
//!   victory structure, `BASEUNDERATTACK` (own) or `ALLYUNDERATTACK`;
//! - `ProductionUpdate::update`: a locally viewed upgrade completed plays
//!   its `ResearchCompleteSound`, else `UPGRADECOMPLETE`, then its
//!   `UnitSpecificSound` (a unit leaving its factory says `VoiceCreated`
//!   through the logic's own sound event);
//! - `DozerAIUpdate`: a building finished by a locally viewed dozer makes
//!   the dozer say `VoiceTaskComplete`;
//! - `Player::setRankLevel`: the local player's rank changing
//!   (`GENERALLEVELUP`).
//!
//! The superweapon, stealing, sabotage, beacon and hero messages come from
//! special powers and the interface and are not raised here.

use super::bank::AudioRandom;
use super::filter::controlling_player;
use iron_dunes_data::eva::{Eva as EvaInfos, EVA_MESSAGE_NAMES};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::{ThingTemplate, KIND_OF_NAMES, RADAR_PRIORITY_NAMES};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    NewObjectContext, Object, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::player::Relationship;
use std::collections::HashMap;

pub const EVA_COUNT: usize = EVA_MESSAGE_NAMES.len();

/// An `EvaMessage` by its name in [`EVA_MESSAGE_NAMES`].
pub fn message(name: &str) -> usize {
    EVA_MESSAGE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("an EVA message name")
}

/// `EvaCheck`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EvaCheck {
    /// Index into the check infos.
    info: usize,
    message: usize,
    time_for_next_check: u32,
    triggered_on_frame: u32,
    already_played: bool,
}

/// `Eva`: the checks waiting or played, and the flags of this frame.
pub struct Eva {
    infos: EvaInfos,
    checks: Vec<EvaCheck>,
    should_play: [bool; EVA_COUNT],
    /// `m_evaSpeech`'s playing handle.
    pub speech: u64,
    /// `GameClientRandomValue`.
    rng: AudioRandom,
}

/// The local player as `Eva::update` sees it.
#[derive(Debug, Clone, Copy)]
pub struct LocalPlayer<'a> {
    pub side: &'a [u8],
    /// `getEnergy()->hasSufficientPower()`.
    pub sufficient_power: bool,
}

impl Eva {
    pub fn new(infos: EvaInfos) -> Self {
        Self {
            infos,
            checks: Vec::new(),
            should_play: [false; EVA_COUNT],
            speech: 0,
            rng: AudioRandom::new(0x0e_7a),
        }
    }

    /// `Eva::setShouldPlay`.
    pub fn set_should_play(&mut self, message: usize) {
        self.should_play[message] = true;
    }

    /// Drops the frame's flags unprobed, for a frame not heard.
    pub fn skip_frame(&mut self) {
        self.should_play = [false; EVA_COUNT];
    }

    /// `Eva::isTimeForCheck`: no check of the message is queued.
    fn is_time_for_check(&self, message: usize) -> bool {
        !self.checks.iter().any(|c| c.message == message)
    }

    /// `messageShouldPlay` with `s_shouldPlayFuncs`: only the first
    /// message, `LOWPOWER`, is `shouldPlayLowPower`; every other one,
    /// `INSUFFICIENTFUNDS` included, is `shouldPlayGenericHandler`, which
    /// takes the flag down (`Eva.cpp:104-160`; in the retail 1.04 binary
    /// the table is `0x513c30` then 52 entries of `0x513c50` and a null).
    /// A low-power player hears only the low-power warning.
    fn message_should_play(&mut self, message: usize, local: &LocalPlayer<'_>) -> bool {
        if message == 0 {
            return !local.sufficient_power;
        }
        std::mem::take(&mut self.should_play[message])
    }

    /// `Eva::playMessage`: queue a check, when the message has an info.
    fn play_message(&mut self, message: usize, frame: u32) {
        let name = EVA_MESSAGE_NAMES[message].as_bytes();
        let Some(info) = self.infos.check_info(name).and_then(|i| {
            self.infos
                .check_infos
                .iter()
                .position(|c| std::ptr::eq(c, i))
        }) else {
            return;
        };
        let between = self.infos.check_infos[info].frames_between_checks;
        self.checks.push(EvaCheck {
            info,
            message,
            time_for_next_check: frame.wrapping_add(between),
            triggered_on_frame: frame,
            already_played: false,
        });
    }

    /// `Eva::update` at logic frame `frame`, with `local` from
    /// `rts::getObservedOrLocalPlayer()`; `speaking` answers
    /// `m_evaSpeech.isCurrentlyPlaying()`. The speech to start, if any:
    /// an event name for the local player (empty when its side has none).
    pub fn update(
        &mut self,
        frame: u32,
        local: Option<LocalPlayer<'_>>,
        speaking: bool,
    ) -> Option<Vec<u8>> {
        // Not in the first frames, when the initial power is still 0.
        if frame < 2 {
            return None;
        }
        let mut speech = None;
        if let Some(local) = local {
            for message in 0..EVA_COUNT {
                if self.is_time_for_check(message) && self.message_should_play(message, &local) {
                    self.play_message(message, frame);
                }
            }
            speech = self.process_playing_messages(frame, &local, speaking);
        }
        // Flags not probed this frame must be raised again.
        self.should_play = [false; EVA_COUNT];
        speech
    }

    /// `Eva::processPlayingMessages`.
    fn process_playing_messages(
        &mut self,
        frame: u32,
        local: &LocalPlayer<'_>,
        speaking: bool,
    ) -> Option<Vec<u8>> {
        let infos = &self.infos.check_infos;
        self.checks.retain(|c| {
            // Played and able to check again next frame.
            if c.time_for_next_check <= frame.wrapping_add(1) && c.already_played {
                return false;
            }
            // Never played and expired.
            let expire = infos[c.info].frames_to_expire;
            !(c.triggered_on_frame.wrapping_add(expire) <= frame && !c.already_played)
        });
        if self.checks.is_empty() || speaking {
            return None;
        }
        let mut stored = None;
        let mut highest = 0;
        for (i, c) in self.checks.iter().enumerate() {
            let priority = infos[c.info].priority;
            if priority > highest && !c.already_played {
                stored = Some(i);
                highest = priority;
            }
        }
        let stored = stored?;
        let info = &infos[self.checks[stored].info];
        let mut name = Vec::new();
        if let Some(sounds) = info
            .side_sounds
            .iter()
            .find(|s| s.side.eq_ignore_ascii_case(local.side))
        {
            if !sounds.sound_names.is_empty() {
                let pick = self.rng.int(0, sounds.sound_names.len() as i32 - 1) as usize;
                name = sounds.sound_names[pick].clone();
            }
        }
        let between = info.frames_between_checks;
        let check = &mut self.checks[stored];
        check.already_played = true;
        check.time_for_next_check = frame.wrapping_add(between);
        Some(name)
    }
}

/// What a [`Notice`] announces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    /// The radar's under-attack sound.
    Radar,
    /// A dozer's `VoiceTaskComplete` for a finished building.
    Built,
    /// An upgrade's `ResearchCompleteSound` or `UnitSpecificSound`.
    Upgrade,
    /// `StealthDetectorUpdate`'s discovered or neutralized sound.
    Stealth,
}

/// A sound the local player's client plays because of a logic event.
#[derive(Debug, Clone, PartialEq)]
pub struct Notice {
    pub cue: Cue,
    pub event: Vec<u8>,
    /// The object it is attached to (`setObjectID`), if any.
    pub owner: Option<ObjectId>,
    /// `setPlayerIndex`.
    pub player: Option<usize>,
}

/// `Radar`'s event ring (`MAX_RADAR_EVENTS`), for `tryEvent`.
#[derive(Debug, Clone)]
struct RadarEvents {
    events: Vec<(RadarEvent, [f32; 2], u32)>,
    next: usize,
    /// `m_lastRadarEvent`: the slot of the newest event.
    last: Option<usize>,
    /// The events created since [`Watch::take_radar_events`] last took
    /// them, for the radar to draw.
    fresh: Vec<(RadarEvent, [f32; 2])>,
}

/// The `RadarEventType`s the logic's state raises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RadarEvent {
    Construction,
    Upgrade,
    UnderAttack,
    StealthDiscovered,
    StealthNeutralized,
    Fake,
}

impl RadarEvent {
    /// `radarColorLookupTable`'s two colours; `RADAR_EVENT_FAKE` is not
    /// drawn (`W3DRadar::drawEvents`).
    pub fn colours(self) -> Option<[[u8; 4]; 2]> {
        match self {
            RadarEvent::Construction => Some([[128, 128, 255, 255], [128, 255, 255, 255]]),
            RadarEvent::Upgrade => Some([[128, 0, 64, 255], [255, 185, 220, 255]]),
            RadarEvent::UnderAttack => Some([[255, 0, 0, 255], [255, 128, 128, 255]]),
            RadarEvent::StealthDiscovered | RadarEvent::StealthNeutralized => {
                Some([[0, 255, 0, 255], [0, 128, 0, 255]])
            }
            RadarEvent::Fake => None,
        }
    }
}

const MAX_RADAR_EVENTS: usize = 64;
/// `LOGICFRAMES_PER_SECOND * 10`.
const FRAMES_BETWEEN_EVENTS: u32 = 300;

impl Default for RadarEvents {
    fn default() -> Self {
        Self {
            events: Vec::with_capacity(MAX_RADAR_EVENTS),
            next: 0,
            last: None,
            fresh: Vec::new(),
        }
    }
}

impl RadarEvents {
    /// `Radar::createEvent`: the next slot of the ring.
    fn create(&mut self, event: RadarEvent, at: [f32; 3], frame: u32) {
        let entry = (event, [at[0], at[1]], frame);
        self.fresh.push((event, [at[0], at[1]]));
        // `RADAR_EVENT_BEACON_PULSE` would leave it; none comes here.
        self.last = Some(self.next);
        if self.events.len() < MAX_RADAR_EVENTS {
            self.events.push(entry);
        } else {
            self.events[self.next] = entry;
        }
        self.next = (self.next + 1) % MAX_RADAR_EVENTS;
    }

    /// `Radar::tryEvent`: refused when an event of the type is close and
    /// recent. Retail's distance is `ex - px * ex - px + ey - py * ey - py`
    /// (the squares lost to precedence), which is far below 250 squared for
    /// any two points on a map: in effect map-wide.
    fn try_event(&mut self, event: RadarEvent, at: [f32; 3], frame: u32) -> bool {
        let (px, py) = (at[0], at[1]);
        for &(kind, [ex, ey], created) in &self.events {
            if kind != event {
                continue;
            }
            let dist_squared = ex - px * ex - px + ey - py * ey - py;
            if dist_squared <= 250.0 * 250.0 && frame.wrapping_sub(created) < FRAMES_BETWEEN_EVENTS
            {
                return false;
            }
        }
        self.create(event, at, frame);
        true
    }
}

/// What [`Watch`] remembers of an object between frames.
#[derive(Debug, Clone)]
struct Seen {
    slot: usize,
    player: usize,
    dead: bool,
    /// `m_lastDamageInfo`'s source id.
    damage_source: ObjectId,
    under_construction: bool,
    /// The upgrades in its production queue.
    queue_upgrades: Vec<usize>,
}

/// Turns logic state changes into EVA flags and notices for the local
/// player.
#[derive(Default)]
pub struct Watch {
    objects: HashMap<ObjectId, Seen>,
    ranks: Vec<i32>,
    radar: RadarEvents,
    /// The local player's message-line messages this frame, in order.
    messages: Vec<UiNote>,
}

/// A message the logic's watch gives the message line
/// (`InGameUI::message`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UiNote {
    /// `ProductionUpdate`'s `UPGRADE:UpgradeComplete` with the upgrade's
    /// display label.
    Upgrade(Vec<u8>),
    /// A fixed label (`Radar::tryUnderAttackEvent`'s `RADAR:...`).
    Label(&'static str),
    /// The community build's switch to its crash-fixed pathfinding at a
    /// frame (`GUI:PathfindingCrashPrevented`).
    PathfindingFailover(u32),
}

/// The community `Pathfinder::forceCleanCells` messages among a frame's
/// events: every player is told.
fn failover_notes<'a>(
    events: impl Iterator<Item = &'a iron_dunes_logic::fx_events::FxEvent>,
) -> Vec<UiNote> {
    events
        .filter_map(|e| match *e {
            iron_dunes_logic::fx_events::FxEvent::PathfindingFailover { frame } => {
                Some(UiNote::PathfindingFailover(frame))
            }
            _ => None,
        })
        .collect()
}

/// `SpecialPowerModule::aboutToDoSpecialPower`'s EVA: a particle cannon,
/// neutron missile, scud storm, GPS scrambler or sneak attack launched,
/// as the local player's own, an ally's (any non-enemy) or an enemy's.
fn superweapon_launched(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    local: usize,
    eva: &mut Eva,
) {
    use iron_dunes_data::special_power::SPECIAL_POWER_NAMES;
    for event in list.fx_events.iter() {
        let iron_dunes_logic::fx_events::FxEvent::SuperweaponLaunched {
            power_type,
            player,
            team,
        } = *event
        else {
            continue;
        };
        let kind = match SPECIAL_POWER_NAMES.get(power_type).copied() {
            Some(
                "SPECIAL_PARTICLE_UPLINK_CANNON"
                | "SUPW_SPECIAL_PARTICLE_UPLINK_CANNON"
                | "LAZR_SPECIAL_PARTICLE_UPLINK_CANNON",
            ) => "PARTICLECANNON",
            Some(
                "SPECIAL_NEUTRON_MISSILE"
                | "NUKE_SPECIAL_NEUTRON_MISSILE"
                | "SUPW_SPECIAL_NEUTRON_MISSILE",
            ) => "NUKE",
            Some("SPECIAL_SCUD_STORM") => "SCUDSTORM",
            Some("SPECIAL_GPS_SCRAMBLER" | "SLTH_SPECIAL_GPS_SCRAMBLER") => "GPS_SCRAMBLER",
            Some("SPECIAL_SNEAK_ATTACK") => "SNEAK_ATTACK",
            _ => continue,
        };
        let whose = if player == local {
            "OWN"
        } else if ctx.players.players[local].get_relationship(ctx.teams, team)
            != Relationship::Enemies
        {
            "ALLY"
        } else {
            "ENEMY"
        };
        eva.set_should_play(message(&format!("SUPERWEAPONLAUNCHED_{whose}_{kind}")));
    }
}

fn kind(template: &ThingTemplate, name: &str) -> bool {
    let bit = KIND_OF_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a KindOf name");
    template.kind_of & (1 << bit) != 0
}

/// `Object::getRadarPriority` is visible (`Radar::isPriorityVisible`):
/// the object was given radar data (`m_radarData`). The template's
/// priority, else `STRUCTURE` for garrisonable or capturable objects.
fn on_radar(template: &ThingTemplate, ctx: &NewObjectContext<'_>) -> bool {
    let invalid = RADAR_PRIORITY_NAMES.iter().position(|&n| n == "INVALID");
    let not_on_radar = RADAR_PRIORITY_NAMES
        .iter()
        .position(|&n| n == "NOT_ON_RADAR");
    let priority = Some(usize::from(template.radar_priority));
    if priority == invalid {
        let garrisonable = template.behavior_modules.iter().any(|n| {
            ctx.things
                .module_data
                .get(n.data)
                .is_some_and(|e| matches!(e.data, ModuleData::GarrisonContain(_)))
        });
        return garrisonable || kind(template, "CAPTURABLE");
    }
    priority != not_on_radar
}

fn active_body(object: &Object) -> Option<&iron_dunes_logic::body::ActiveBody> {
    object.modules.iter().find_map(|m| match &m.state {
        ModuleState::ActiveBody(b) => Some(b),
        _ => None,
    })
}

fn queue(object: &Object) -> Vec<usize> {
    let mut upgrades = Vec::new();
    for m in &object.modules {
        if let ModuleState::Production(p) = &m.state {
            upgrades.extend(p.queue.iter().filter_map(|e| e.upgrade));
        }
    }
    upgrades
}

impl Watch {
    /// The radar events created since the last call, oldest first.
    pub fn take_radar_events(&mut self) -> Vec<(RadarEvent, [f32; 2])> {
        std::mem::take(&mut self.radar.fresh)
    }

    /// The message-line messages since the last call, oldest first:
    /// finished upgrades (`ProductionUpdate`'s `UPGRADE:UpgradeComplete`,
    /// told only for a label that is set) and the radar's attack notes.
    pub fn take_messages(&mut self) -> Vec<UiNote> {
        std::mem::take(&mut self.messages)
    }

    /// `Radar::getLastEventLoc`: where the newest radar event is.
    pub fn last_radar_event(&self) -> Option<[f32; 2]> {
        self.radar
            .last
            .and_then(|slot| self.radar.events.get(slot))
            .map(|e| e.1)
    }

    /// Compares the frame with the last one: raises `eva`'s flags and
    /// returns the frame's notices for the local player `local`.
    pub fn observe(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        local: usize,
        eva: &mut Eva,
        misc: &iron_dunes_data::audio::MiscAudio,
    ) -> Vec<Notice> {
        let now = ctx.frame.saturating_sub(1);
        let mut out = Vec::new();
        let players = &ctx.players.players;
        let first = self.ranks.is_empty();
        // `setRankLevel` for the local player (`isLocalPlayer`).
        let ranks: Vec<i32> = players.iter().map(|p| p.rank_level).collect();
        if !first && ranks.get(local) != self.ranks.get(local) {
            eva.set_should_play(message("GENERALLEVELUP"));
        }
        self.ranks = ranks;
        // `attemptDamage`'s under-attack events, in the order dealt: the
        // radar's suppression lets the first of a frame's hits through.
        for event in list.fx_events.iter() {
            let iron_dunes_logic::fx_events::FxEvent::UnderAttack {
                template,
                team,
                player,
                position,
                ..
            } = *event
            else {
                continue;
            };
            let template = &ctx.things.templates[template];
            if player == local && on_radar(template, ctx) {
                self.under_attack(
                    template, team, position, player, local, ctx, eva, misc, &mut out,
                );
            }
        }
        let previous = std::mem::take(&mut self.objects);
        let mut seen: HashMap<ObjectId, Seen> = HashMap::with_capacity(list.registered.len());
        for &slot in &list.registered {
            let object = &list.objects[slot];
            let template = &ctx.things.templates[object.template];
            let player = controlling_player(ctx, object.team);
            let body = active_body(object);
            let upgrades = queue(object);
            let now_seen = Seen {
                slot,
                player,
                dead: object.effectively_dead,
                damage_source: body.map_or(INVALID_ID, |b| b.last_damage_source),
                under_construction: object.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0,
                queue_upgrades: upgrades,
            };
            if let Some(before) = previous.get(&object.id) {
                if !before.dead && now_seen.dead {
                    let self_inflicted = now_seen.damage_source == object.id;
                    self.lost(object, template, player, local, self_inflicted, now, eva);
                }
                // `DozerAIUpdate`: construction complete.
                if before.under_construction && !now_seen.under_construction && !now_seen.dead {
                    if let Some(dozer) = list.find(object.builder) {
                        let dozer = &list.objects[dozer];
                        if controlling_player(ctx, dozer.team) == local {
                            if let Some(event) =
                                ctx.things.templates[dozer.template].audio[9].clone()
                            {
                                out.push(Notice {
                                    cue: Cue::Built,
                                    event,
                                    owner: Some(dozer.id),
                                    player: None,
                                });
                            }
                            self.radar
                                .create(RadarEvent::Construction, object.position, now);
                        }
                    }
                }
                // `ProductionUpdate`: upgrades that left the queue complete.
                for &u in &before.queue_upgrades {
                    if now_seen.queue_upgrades.contains(&u) {
                        continue;
                    }
                    let Some(upgrade) = ctx.upgrades.templates.get(u) else {
                        continue;
                    };
                    let mask = iron_dunes_logic::upgrade::template_mask(upgrade);
                    let done = object.upgrades_completed & mask != 0
                        || players
                            .get(player)
                            .is_some_and(|p| p.upgrades_completed & mask != 0);
                    if !done || player != local || upgrade.display_name_label.is_empty() {
                        continue;
                    }
                    self.messages
                        .push(UiNote::Upgrade(upgrade.display_name_label.clone()));
                    self.radar.create(RadarEvent::Upgrade, object.position, now);
                    if !upgrade.research_sound.is_empty() {
                        out.push(Notice {
                            cue: Cue::Upgrade,
                            event: upgrade.research_sound.clone(),
                            owner: Some(object.id),
                            player: None,
                        });
                    } else {
                        eva.set_should_play(message("UPGRADECOMPLETE"));
                    }
                    if !upgrade.unit_specific_sound.is_empty() {
                        out.push(Notice {
                            cue: Cue::Upgrade,
                            event: upgrade.unit_specific_sound.clone(),
                            owner: Some(object.id),
                            player: None,
                        });
                    }
                }
            }
            seen.insert(object.id, now_seen);
        }
        // Objects destroyed in the frame they died.
        for (id, before) in &previous {
            if seen.contains_key(id) || before.dead {
                continue;
            }
            let Some(object) = list.objects.get(before.slot) else {
                continue;
            };
            if object.effectively_dead {
                let template = &ctx.things.templates[object.template];
                let self_inflicted = before.damage_source == *id;
                self.lost(
                    object,
                    template,
                    before.player,
                    local,
                    self_inflicted,
                    now,
                    eva,
                );
            }
        }
        self.objects = seen;
        self.stealth_revealed(list, ctx, local, eva, misc, &mut out);
        superweapon_launched(list, ctx, local, eva);
        self.messages.extend(failover_notes(list.fx_events.iter()));
        out
    }

    /// `StealthDetectorUpdate::update`'s feedback for a newly revealed
    /// stealthed object: the detecting player hears it discovered when the
    /// radar takes the event (`tryEvent`); the revealed player hears it
    /// neutralized, after `tryEvent` for a mine-like object and always
    /// after `createEvent` otherwise. Each adds its message and EVA event.
    fn stealth_revealed(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        local: usize,
        eva: &mut Eva,
        misc: &iron_dunes_data::audio::MiscAudio,
        out: &mut Vec<Notice>,
    ) {
        let now = ctx.frame.saturating_sub(1);
        for event in list.fx_events.iter() {
            let iron_dunes_logic::fx_events::FxEvent::StealthRevealed {
                position,
                detector_player,
                target_player,
                mine_like,
                enemy_eva,
                own_eva,
                ..
            } = *event
            else {
                continue;
            };
            let mut feedback = |field: &str, player: usize, message: Option<usize>, label| {
                let event = misc.sound(field).map(<[u8]>::to_vec).unwrap_or_default();
                if !event.is_empty() {
                    out.push(Notice {
                        cue: Cue::Stealth,
                        event,
                        owner: None,
                        player: Some(player),
                    });
                }
                self.messages.push(UiNote::Label(label));
                if let Some(message) = message {
                    eva.set_should_play(message);
                }
            };
            if local == detector_player
                && self
                    .radar
                    .try_event(RadarEvent::StealthDiscovered, position, now)
            {
                feedback(
                    "StealthDiscoveredSound",
                    detector_player,
                    enemy_eva,
                    "MESSAGE:StealthDiscovered",
                );
            }
            if local == target_player {
                let neutralized = RadarEvent::StealthNeutralized;
                let shown = if mine_like {
                    self.radar.try_event(neutralized, position, now)
                } else {
                    self.radar.create(neutralized, position, now);
                    true
                };
                if shown {
                    feedback(
                        "StealthNeutralizedSound",
                        target_player,
                        own_eva,
                        "MESSAGE:StealthNeutralized",
                    );
                }
            }
        }
    }

    /// `Object::onDie`'s EVA: a locally viewed loss not self-inflicted
    /// (`m_sourceID == getID()`, approximated by the last damage's source).
    #[allow(clippy::too_many_arguments)]
    fn lost(
        &mut self,
        object: &Object,
        template: &ThingTemplate,
        player: usize,
        local: usize,
        self_inflicted: bool,
        now: u32,
        eva: &mut Eva,
    ) {
        if player != local || self_inflicted {
            return;
        }
        if kind(template, "STRUCTURE") && kind(template, "MP_COUNT_FOR_VICTORY") {
            eva.set_should_play(message("BUILDINGLOST"));
        } else if kind(template, "INFANTRY") || kind(template, "VEHICLE") {
            eva.set_should_play(message("UNITLOST"));
            // A fake radar event for the space bar to jump to.
            self.radar.try_event(RadarEvent::Fake, object.position, now);
        }
    }

    /// `Radar::tryUnderAttackEvent`.
    #[allow(clippy::too_many_arguments)]
    fn under_attack(
        &mut self,
        template: &ThingTemplate,
        team: usize,
        position: [f32; 3],
        player: usize,
        local: usize,
        ctx: &NewObjectContext<'_>,
        eva: &mut Eva,
        misc: &iron_dunes_data::audio::MiscAudio,
        out: &mut Vec<Notice>,
    ) {
        let now = ctx.frame.saturating_sub(1);
        if !self.radar.try_event(RadarEvent::UnderAttack, position, now) {
            return;
        }
        let sound = |field: &str| misc.sound(field).map(<[u8]>::to_vec).unwrap_or_default();
        let event = if kind(template, "INFANTRY") || kind(template, "VEHICLE") {
            if kind(template, "HARVESTER") {
                self.messages
                    .push(UiNote::Label("RADAR:HarvesterUnderAttack"));
                sound("RadarNotifyHarvesterUnderAttackSound")
            } else {
                self.messages.push(UiNote::Label("RADAR:UnitUnderAttack"));
                // Retail plays the structure sound for units too.
                sound("RadarNotifyStructureUnderAttackSound")
            }
        } else if kind(template, "STRUCTURE") && kind(template, "MP_COUNT_FOR_VICTORY") {
            if player == local {
                eva.set_should_play(message("BASEUNDERATTACK"));
            } else if ctx.players.players[local].get_relationship(ctx.teams, team)
                == Relationship::Allies
            {
                eva.set_should_play(message("ALLYUNDERATTACK"));
            }
            self.messages
                .push(UiNote::Label("RADAR:StructureUnderAttack"));
            sound("RadarNotifyStructureUnderAttackSound")
        } else {
            self.messages.push(UiNote::Label("RADAR:UnderAttack"));
            sound("RadarNotifyStructureUnderAttackSound")
        };
        if !event.is_empty() {
            out.push(Notice {
                cue: Cue::Radar,
                event,
                owner: None,
                player: Some(local),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_data::eva::{EvaCheckInfo, EvaSideSounds};

    fn infos() -> EvaInfos {
        let info = |name: &str, priority: u32, between: u32, expire: u32| EvaCheckInfo {
            message: Some(message(name)),
            frames_between_checks: between,
            frames_to_expire: expire,
            priority,
            side_sounds: vec![EvaSideSounds {
                side: b"America".to_vec(),
                sound_names: vec![format!("{name}_A").into_bytes()],
            }],
        };
        EvaInfos {
            check_infos: vec![
                info("LOWPOWER", 2, 900, 150),
                info("UNITLOST", 1, 300, 150),
                info("BASEUNDERATTACK", 5, 900, 150),
            ],
        }
    }

    fn local(power: bool) -> LocalPlayer<'static> {
        LocalPlayer {
            side: b"america",
            sufficient_power: power,
        }
    }

    #[test]
    fn speaks_by_priority_and_waits_between_checks() {
        let mut eva = Eva::new(infos());
        // Nothing in the first two frames, even with a flag up.
        eva.set_should_play(message("UNITLOST"));
        assert_eq!(eva.update(1, Some(local(true)), false), None);
        // A unit lost and the base attacked together: the base first, the
        // side matched without case.
        eva.set_should_play(message("UNITLOST"));
        eva.set_should_play(message("BASEUNDERATTACK"));
        assert_eq!(
            eva.update(10, Some(local(true)), false),
            Some(b"BASEUNDERATTACK_A".to_vec())
        );
        // While it speaks the unit loss waits; it plays once speech ends.
        assert_eq!(eva.update(11, Some(local(true)), true), None);
        assert_eq!(
            eva.update(12, Some(local(true)), false),
            Some(b"UNITLOST_A".to_vec())
        );
        // A new loss within FramesBetweenChecks of the queued check is
        // not checked again; after it, it is.
        eva.set_should_play(message("UNITLOST"));
        assert_eq!(eva.update(100, Some(local(true)), false), None);
        eva.set_should_play(message("UNITLOST"));
        assert_eq!(eva.update(320, Some(local(true)), false), None);
        eva.set_should_play(message("UNITLOST"));
        assert_eq!(
            eva.update(321, Some(local(true)), false),
            Some(b"UNITLOST_A".to_vec())
        );
    }

    #[test]
    fn expires_and_low_power() {
        let mut eva = Eva::new(infos());
        eva.set_should_play(message("UNITLOST"));
        // Speech plays through FramesToExpire: the loss expires unheard.
        assert_eq!(eva.update(10, Some(local(true)), true), None);
        assert_eq!(eva.update(160, Some(local(true)), false), None);
        // Low power needs no flag.
        assert_eq!(
            eva.update(161, Some(local(false)), false),
            Some(b"LOWPOWER_A".to_vec())
        );
        // A side without sounds speaks nothing.
        let mut eva = Eva::new(infos());
        let china = LocalPlayer {
            side: b"China",
            ..local(false)
        };
        assert_eq!(eva.update(5, Some(china), false), Some(Vec::new()));
    }

    /// Low power speaks the low-power warning only: insufficient funds is
    /// the generic handler's, so it needs its flag, as when a build is
    /// refused for money.
    #[test]
    fn low_power_never_says_insufficient_funds() {
        let mut infos = infos();
        infos.check_infos.push(EvaCheckInfo {
            message: Some(message("INSUFFICIENTFUNDS")),
            frames_between_checks: 300,
            frames_to_expire: 150,
            priority: 3,
            side_sounds: vec![EvaSideSounds {
                side: b"America".to_vec(),
                sound_names: vec![b"INSUFFICIENTFUNDS_A".to_vec()],
            }],
        });
        let mut eva = Eva::new(infos);
        // Funds outrank low power, but without the flag only the
        // low-power warning plays, now and after its wait.
        assert_eq!(
            eva.update(10, Some(local(false)), false),
            Some(b"LOWPOWER_A".to_vec())
        );
        for frame in 11..2000 {
            let said = eva.update(frame, Some(local(false)), false);
            assert_ne!(said, Some(b"INSUFFICIENTFUNDS_A".to_vec()), "frame {frame}");
        }
        // Flagged, it plays.
        eva.set_should_play(message("INSUFFICIENTFUNDS"));
        assert_eq!(
            eva.update(2000, Some(local(true)), false),
            Some(b"INSUFFICIENTFUNDS_A".to_vec())
        );
    }

    #[test]
    fn a_pathfinding_failover_is_told_with_its_frame() {
        use iron_dunes_logic::fx_events::FxEvent;
        let events = [
            FxEvent::MiscSoundAt {
                field: "AllCheerSound",
                position: None,
                player: None,
            },
            FxEvent::PathfindingFailover { frame: 29129 },
        ];
        let notes = failover_notes(events.iter());
        assert_eq!(notes, vec![UiNote::PathfindingFailover(29129)]);
    }

    #[test]
    fn radar_suppression_is_map_wide() {
        let mut radar = RadarEvents::default();
        assert!(radar.try_event(RadarEvent::UnderAttack, [100.0, 100.0, 0.0], 10));
        // Far away but within ten seconds: refused, as retail's distance
        // formula makes every point close.
        assert!(!radar.try_event(RadarEvent::UnderAttack, [3000.0, 2500.0, 0.0], 200));
        assert!(radar.try_event(RadarEvent::Fake, [3000.0, 2500.0, 0.0], 200));
        assert!(radar.try_event(RadarEvent::UnderAttack, [3000.0, 2500.0, 0.0], 310));
    }
}
