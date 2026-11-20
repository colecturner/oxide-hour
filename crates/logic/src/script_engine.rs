// Based on EA's ScriptEngine.cpp and Scripts.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ScriptEngine`: each frame, before the objects' updates, every side's
//! active scripts test their conditions and run their actions. Counters,
//! timers, flags and calling scripts live here; the other conditions and
//! actions are in [`crate::script_conditions`] and
//! [`crate::script_actions`]. Script debugging and the screen's fades are
//! not part of the game's logic.

use crate::contain::relationship;
use crate::object::{NewObjectContext, ObjectList};
use crate::partition;
use crate::player::{PlayerList, Relationship};
use crate::team::TeamFactory;
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_map::script::{Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::SidesList;
use std::collections::HashMap;
use std::io;
use std::rc::Rc;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: u32 = 30;
/// `LOGICFRAMES_PER_MSEC_REAL`.
const LOGICFRAMES_PER_MSEC: f32 = 30.0 / 1000.0;

/// `TCounter`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Counter {
    pub name: Vec<u8>,
    pub value: i32,
    pub is_countdown_timer: bool,
}

/// `NONE_STRING`.
const NONE_STRING: &[u8] = b"<none>";
/// `THIS_TEAM`.
pub(crate) const THIS_TEAM: &[u8] = b"<This Team>";
/// `THIS_OBJECT`.
const THIS_OBJECT: &[u8] = b"<This Object>";
/// `THIS_PLAYER`.
const THIS_PLAYER: &[u8] = b"<This Player>";
/// `LOCAL_PLAYER`.
const LOCAL_PLAYER: &[u8] = b"<Local Player>";
/// `THE_PLAYER`.
const THE_PLAYER: &[u8] = b"ThePlayer";
/// `TEAM_THE_PLAYER`.
const TEAM_THE_PLAYER: &[u8] = b"teamThePlayer";
/// `THIS_PLAYER_ENEMY`.
pub(crate) const THIS_PLAYER_ENEMY: &[u8] = b"<This Player's Enemy>";

/// `NamedReveal`.
#[derive(Debug, Clone, PartialEq)]
pub struct NamedReveal {
    pub name: Vec<u8>,
    pub waypoint: Vec<u8>,
    pub radius: f32,
    pub player: Vec<u8>,
}

/// A condition's `m_customData` and `m_customFrame`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ConditionCache {
    pub data: i32,
    pub frame: u32,
}

/// One script's own state beside what the map says of it.
#[derive(Debug, Clone, PartialEq)]
pub struct RunningScript {
    pub script: Rc<Script>,
    pub active: bool,
    /// `m_frameToEvaluate`.
    pub frame_to_evaluate: u32,
    /// `m_conditionTeamName`.
    pub condition_team_name: Vec<u8>,
}

/// One group's own state.
#[derive(Debug, Clone, PartialEq)]
pub struct RunningGroup {
    pub name: Vec<u8>,
    pub active: bool,
    pub is_subroutine: bool,
    pub scripts: Vec<RunningScript>,
}

/// A side's `ScriptList`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SideScripts {
    /// Whether the side has a `ScriptList` at all (`SidesList::xfer`
    /// writes it); a side without one has no scripts.
    pub has_list: bool,
    pub scripts: Vec<RunningScript>,
    pub groups: Vec<RunningGroup>,
}

/// Where a script is kept: its side, its group if any, and its place.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ScriptAt {
    side: usize,
    group: Option<usize>,
    script: usize,
}

/// `MAX_SPIN_COUNT`.
const MAX_SPIN_COUNT: i32 = 20;

/// `SequentialScript`: a script a team or an object runs an action at a time,
/// and those to follow it.
#[derive(Debug, Clone, PartialEq)]
pub struct SequentialScript {
    pub team: Option<usize>,
    pub object: crate::object::ObjectId,
    pub script: Rc<Script>,
    /// `m_currentInstruction`, starting at -1.
    pub current_instruction: i32,
    /// `m_timesToLoop`: 0 is once, above it counts down, and below loops on.
    pub times_to_loop: i32,
    /// `m_framesToWait`: -1 is none, 0 goes on, and above counts down.
    pub frames_to_wait: i32,
    pub dont_advance_instruction: bool,
    pub next: Option<Box<SequentialScript>>,
}

/// `FRAMES_TO_SHOW_WIN_LOSE_MESSAGE`.
pub(crate) const FRAMES_TO_SHOW_WIN_LOSE_MESSAGE: i32 = 120;
/// `ATTACK_PRIORITY_DEFAULT`.
const ATTACK_PRIORITY_DEFAULT: i32 = 1;
/// `MAX_ATTACK_PRIORITIES`.
const MAX_ATTACK_PRIORITIES: usize = 256;
/// `MAX_COUNTERS` and `MAX_FLAGS` (`ScriptEngine.h:218`): the slots,
/// slot 0 included.
pub(crate) const MAX_COUNTERS: usize = 256;
pub(crate) const MAX_FLAGS: usize = 256;

/// `AttackPriorityInfo`: a set's name, and what it thinks of each template.
#[derive(Debug, Clone, PartialEq)]
pub struct AttackPriorityInfo {
    pub name: Vec<u8>,
    pub default_priority: i32,
    pub priorities: HashMap<usize, i32>,
}

impl AttackPriorityInfo {
    fn new(name: &[u8]) -> Self {
        Self {
            name: name.to_vec(),
            default_priority: ATTACK_PRIORITY_DEFAULT,
            priorities: HashMap::new(),
        }
    }

    /// `getPriority`.
    pub(crate) fn priority(&self, template: usize) -> i32 {
        self.priorities
            .get(&template)
            .copied()
            .unwrap_or(self.default_priority)
    }
}

/// The engine's state, `None` on the object list when no scripts are run.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ScriptEngine {
    pub sides: Vec<SideScripts>,
    /// `m_counters`, starting at 1 in the original. Found by name.
    pub counters: Vec<Counter>,
    /// Each counter's place by its name.
    pub counter_at: HashMap<Vec<u8>, usize>,
    /// `m_counters[0]`: every name past the `MAX_COUNTERS` - 1 named ones
    /// shares it, and the countdown never decrements it.
    pub spare_counter: Counter,
    /// `m_flags`, found by name.
    pub flags: Vec<(Vec<u8>, bool)>,
    /// Each flag's place by its name.
    pub flag_at: HashMap<Vec<u8>, usize>,
    /// `m_flags[0]`, shared as `spare_counter` is.
    pub spare_flag: (Vec<u8>, bool),
    /// `m_endGameTimer`, -1 until the game is ending.
    pub end_game_timer: i32,
    pub first_update: bool,
    /// `m_currentPlayer`.
    pub current_player: Option<usize>,
    /// The player each side's scripts run as. `new_map` leaves this empty,
    /// which keeps retail's side-index mapping (`m_currentPlayer =
    /// ThePlayerList->getNthPlayer(i)`); `new_map_for_players` fills it by
    /// resolving each side's `playerName`, a deliberate compatibility
    /// deviation for staged games whose live sides are not index-aligned
    /// with the player list.
    pub side_players: Vec<Option<usize>>,
    /// `TheCampaignManager->getCurrentCampaign()->m_isChallengeCampaign`,
    /// which the caller sets from `Campaign::isChallengeCampaign`. In a
    /// challenge game `ThePlayer` and `teamThePlayer` mean the local player
    /// (`reference/ea-ScriptEngine.cpp:5834-5838`, `:5959-5963`); otherwise
    /// they are ordinary names.
    pub challenge: bool,
    /// `m_conditionTeam` and `m_callingTeam`, indexes into the teams.
    pub condition_team: Option<usize>,
    pub calling_team: Option<usize>,
    /// `m_callingObject`.
    pub calling_object: Option<usize>,
    /// `m_namedObjects`: the object by each name, none once it has gone.
    pub named: HashMap<Vec<u8>, Option<usize>>,
    /// `m_objectCounts`, by player and the type's name.
    pub object_counts: HashMap<(usize, Vec<u8>), i32>,
    /// `m_sequentialScripts`.
    pub sequential_scripts: Vec<SequentialScript>,
    /// `m_conditionObject`.
    pub condition_object: Option<usize>,
    /// `m_freezeByScript`: the rest of the frame does not run.
    pub freeze_by_script: bool,
    /// `TheCampaignManager->SetVictorious`, once a script ends the game.
    pub victorious: Option<bool>,
    /// `m_attackPriorityInfo`: the first is the default, with no name.
    pub attack_infos: Vec<AttackPriorityInfo>,
    /// `m_chooseVictimAlwaysUsesNormal`.
    pub choose_victim_always_uses_normal: bool,
    /// `m_triggeredSpecialPowers`, `m_midwaySpecialPowers` and
    /// `m_finishedSpecialPowers`: player, power and source, oldest first.
    pub triggered_special_powers: Vec<(usize, Vec<u8>, crate::object::ObjectId)>,
    pub midway_special_powers: Vec<(usize, Vec<u8>, crate::object::ObjectId)>,
    pub finished_special_powers: Vec<(usize, Vec<u8>, crate::object::ObjectId)>,
    /// `m_acquiredSciences`.
    pub acquired_sciences: Vec<(usize, iron_dunes_data::science::ScienceType)>,
    /// `m_completedUpgrades`.
    pub completed_upgrades: Vec<(usize, Vec<u8>, crate::object::ObjectId)>,
    /// What a `SKIRMISH_SPECIAL_POWER_READY` condition's power parameter
    /// keeps in its integer, by the parameter's address.
    pub power_ready_frames: HashMap<usize, i32>,
    /// `m_namedReveals`.
    pub named_reveals: Vec<NamedReveal>,
    /// `m_toppleDirections`, by object name.
    pub topple_directions: HashMap<Vec<u8>, [f32; 3]>,
    /// `m_objectsShouldReceiveDifficultyBonus`.
    pub objects_should_receive_difficulty_bonus: bool,
    /// `ScriptEngine::m_globalDifficulty` (`ScriptEngine.cpp:8820`): the
    /// game's difficulty (0 easy, 1 normal, 2 hard). `prepareNewGame` sets
    /// it from `MSG_NEW_GAME`'s second argument.
    pub global_difficulty: i32,
    /// `m_allObjectTypeLists`, by name.
    pub object_type_lists: HashMap<Vec<u8>, Vec<Vec<u8>>>,
    /// Each player parameter's resolved player, by its address.
    pub player_params: HashMap<usize, Option<usize>>,
    /// Each condition's cache, by its address.
    pub condition_caches: HashMap<usize, ConditionCache>,
    /// The templates that are build facilities, once asked for.
    pub(crate) build_facilities: Option<Rc<std::collections::HashSet<usize>>>,
    /// `s_transportStatuses`: frame and rider count by object id.
    pub transport_statuses: HashMap<crate::object::ObjectId, (u32, usize)>,
    /// The client's script actions (camera, sound, captions, the radar
    /// and the rest `executeAction` hands to the view and the in-game
    /// UI), in the order they ran, for a client to take; not kept unless
    /// a client asks for them with `Some`.
    pub client_actions: Option<Vec<ScriptAction>>,
    /// The tactical view and the audio the client's actions reach as they
    /// run, for what the logic asks back of them; none without a client.
    pub view: Option<ViewHook>,
    /// The logic random draws a scripted (logical) sound makes, by event
    /// name; see [`logical_audio_draws`]. `None` makes none.
    pub logical_audio: Option<Rc<HashMap<Vec<u8>, Vec<i32>>>>,
    /// `m_testingSpeech`: each speech event `HAS_FINISHED_SPEECH` has
    /// asked about and the frame it ends on, the newest first.
    pub testing_speech: Vec<(Vec<u8>, u32)>,
    /// `m_testingAudio`, the same for `HAS_FINISHED_AUDIO`.
    pub testing_audio: Vec<(Vec<u8>, u32)>,
    /// `TheAudio->getAudioLengthMS` of an event by name, from the game's
    /// sound files; none makes every length 0.
    pub audio_length: Option<AudioLengthHook>,
}

/// `AudioManager::getAudioLengthMS` for an `AudioEventRTS` made from an
/// event's name: the host reads the sound files.
#[derive(Clone)]
pub struct AudioLengthHook(pub Rc<AudioLengthFn>);

/// An event's name to its length in milliseconds.
pub type AudioLengthFn = dyn Fn(&[u8]) -> f32;

impl std::fmt::Debug for AudioLengthHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("AudioLengthHook")
    }
}

/// The sound files are the host's, not the logic's state.
impl PartialEq for AudioLengthHook {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// Give the list's script engine the host's audio lengths.
pub fn set_audio_length(list: &mut ObjectList, hook: AudioLengthHook) {
    if let Some(engine) = &mut list.scripts {
        engine.audio_length = Some(hook);
    }
}

/// `MSEC_PER_LOGICFRAME_REAL` (`GameCommon.h:76`).
const MSEC_PER_LOGICFRAME_REAL: f32 = 1000.0 / LOGICFRAMES_PER_SECOND as f32;

/// `ScriptEngine::isSpeechComplete` (`speech`) and `isAudioComplete`
/// with `removeFromList`: the first time an event is asked about, it ends
/// its length in frames after this frame, however long ago it began
/// playing; asked on or after that frame, it is complete and forgotten
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/
/// ScriptEngine/ScriptEngine.cpp:7292-7360`). `REAL_TO_UNSIGNEDINT`
/// truncates.
pub(crate) fn is_audio_complete(
    list: &mut ObjectList,
    frame: u32,
    name: &[u8],
    speech: bool,
) -> bool {
    let e = engine(list);
    let at = {
        let testing = if speech {
            &e.testing_speech
        } else {
            &e.testing_audio
        };
        testing.iter().position(|(n, _)| n == name)
    };
    let at = match at {
        Some(at) => at,
        None => {
            let length = e.audio_length.as_ref().map_or(0.0, |hook| (hook.0)(name));
            let frames = (length / MSEC_PER_LOGICFRAME_REAL) as u32;
            let testing = if speech {
                &mut e.testing_speech
            } else {
                &mut e.testing_audio
            };
            testing.insert(0, (name.to_vec(), frames + frame));
            0
        }
    };
    let testing = if speech {
        &mut e.testing_speech
    } else {
        &mut e.testing_audio
    };
    if frame >= testing[at].1 {
        testing.remove(at);
        return true;
    }
    false
}

/// What the logic asks of the client's tactical view (`TheTacticalView`)
/// and audio (`TheAudio`), and the client's actions it hands them as they
/// run (`ScriptActions::executeAction`).
pub trait ScriptView {
    /// A client's action, as `executeAction` runs it.
    fn action(&mut self, action: &ScriptAction, list: &ObjectList, ctx: &NewObjectContext<'_>);
    /// `View::isTimeFrozen`: `cameraModFreezeTime` latched it.
    fn is_time_frozen(&self) -> bool;
    /// `View::isCameraMovementFinished`.
    fn is_camera_movement_finished(&self) -> bool;
    /// `AudioManager::hasMusicTrackCompleted(trackName, numberOfTimes)`.
    fn has_music_track_completed(&self, track: &[u8], times: i32) -> bool;
}

/// The client's [`ScriptView`], shared with the client that made it.
#[derive(Clone)]
pub struct ViewHook(pub Rc<std::cell::RefCell<dyn ScriptView>>);

impl std::fmt::Debug for ViewHook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("ViewHook")
    }
}

/// The view is the client's, not the logic's state.
impl PartialEq for ViewHook {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

/// The client's view, if it has one.
pub(crate) fn view(list: &ObjectList) -> Option<ViewHook> {
    list.scripts.as_ref().and_then(|e| e.view.clone())
}

/// `TheTacticalView->isTimeFrozen() && !isCameraMovementFinished()`.
pub fn time_frozen_by_view(list: &ObjectList) -> bool {
    view(list).is_some_and(|v| {
        let v = v.0.borrow();
        v.is_time_frozen() && !v.is_camera_movement_finished()
    })
}

/// Give the list's script engine the audio events' logical draws.
pub fn set_logical_audio(list: &mut ObjectList, audio: &iron_dunes_data::audio::AudioEvents) {
    if let Some(engine) = &mut list.scripts {
        engine.logical_audio = Some(Rc::new(logical_audio_draws(audio)));
    }
}

/// `AudioManager::addAudioEvent` for an `AudioEventRTS` a script marked
/// logical (`setIsLogicalAudio(true)`), with every audio type on and no
/// uninterruptible speech playing: each event's logic random draws, as
/// the upper bound of each `GameLogicRandomValue(0, hi)`.
/// `generateFilename` draws a sound index for a sound effect with
/// `AC_RANDOM` and sounds (music and streams take their file); then
/// `generatePlayInfo` draws an attack and a decay sound where the event
/// has any. Pitch, volume and delay use the audio random stream.
pub fn logical_audio_draws(
    audio: &iron_dunes_data::audio::AudioEvents,
) -> HashMap<Vec<u8>, Vec<i32>> {
    use iron_dunes_data::audio::{AudioType, AUDIO_CONTROL_NAMES};
    let random = 1
        << AUDIO_CONTROL_NAMES
            .iter()
            .position(|n| *n == "RANDOM")
            .expect("AC_RANDOM");
    audio
        .infos
        .iter()
        .map(|(name, info)| {
            let mut draws = Vec::new();
            if info.sound_type == AudioType::SoundEffect
                && !info.sounds.is_empty()
                && info.control & random != 0
            {
                draws.push(info.sounds.len() as i32 - 1);
            }
            for sounds in [&info.attack_sounds, &info.decay_sounds] {
                if !sounds.is_empty() {
                    draws.push(sounds.len() as i32 - 1);
                }
            }
            (name.clone(), draws)
        })
        .collect()
}

pub(crate) fn engine(list: &mut ObjectList) -> &mut ScriptEngine {
    list.scripts.as_mut().expect("the script engine")
}

impl ScriptEngine {
    /// `findAttackInfo` with `addIfNotFound`: none once the sets run out.
    pub(crate) fn find_or_add_attack_info(
        &mut self,
        name: &[u8],
    ) -> Option<&mut AttackPriorityInfo> {
        let at = match self
            .attack_infos
            .iter()
            .skip(1)
            .position(|i| i.name == name)
        {
            Some(at) => at + 1,
            None if self.attack_infos.len() < MAX_ATTACK_PRIORITIES => {
                self.attack_infos.push(AttackPriorityInfo::new(name));
                self.attack_infos.len() - 1
            }
            None => return None,
        };
        Some(&mut self.attack_infos[at])
    }

    /// `getAttackInfo`: the set by that name, else the default.
    pub(crate) fn attack_info_named(&self, name: &[u8]) -> usize {
        self.attack_infos
            .iter()
            .skip(1)
            .position(|i| i.name == name)
            .map_or(0, |at| at + 1)
    }

    /// The player a side's scripts run as. Without a map the side index is
    /// the player index, as `new_map` has always meant.
    fn player_for_side(&self, side: usize) -> Option<usize> {
        if self.side_players.is_empty() {
            Some(side)
        } else {
            self.side_players.get(side).copied().flatten()
        }
    }
}

/// `Object`'s use of its team's attack priority name: a set by that name, if
/// there is one, for the AI module.
pub(crate) fn team_attack_info(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    team: usize,
) -> Option<usize> {
    let name = &ctx.teams.prototypes[ctx.teams.teams[team].prototype].attack_priority_name;
    if name.is_empty() {
        return None;
    }
    let engine = list.scripts.as_ref()?;
    match engine.attack_info_named(name) {
        0 => None,
        info => Some(info),
    }
}

fn running(script: &Script) -> RunningScript {
    RunningScript {
        script: Rc::new(script.clone()),
        active: script.is_active,
        frame_to_evaluate: 0,
        condition_team_name: Vec::new(),
    }
}

/// `ScriptList::addScript(script, 0)`: put each script at the head of a
/// side's list, in iteration order (so the last one ends up first). Retail
/// uses this for `MultiplayerScripts.scb` after `newMap`, so the new scripts
/// never went through `checkConditionsForTeamNames` and keep frame zero.
pub fn add_scripts_at_side_head(engine: &mut ScriptEngine, side: usize, scripts: &[Script]) {
    if side >= engine.sides.len() {
        engine.sides.resize_with(side + 1, SideScripts::default);
    }
    engine.sides[side].has_list = true;
    for script in scripts {
        engine.sides[side].scripts.insert(0, running(script));
    }
}

/// `ScriptEngine::newMap`, as a new game starts, before the map's objects
/// are made, given the sides' scripts in order: `m_firstUpdate`, and for
/// every script, even inactive ones, its first time to evaluate, drawn if
/// it evaluates periodically, and the team its conditions look at.
pub fn new_map(
    teams: &TeamFactory,
    name_keys: &mut NameKeyGenerator,
    random: &mut Random,
    sides: &[Option<&ScriptList>],
) -> Box<ScriptEngine> {
    let mut engine = ScriptEngine {
        end_game_timer: -1,
        first_update: true,
        objects_should_receive_difficulty_bonus: true,
        global_difficulty: 1,
        attack_infos: vec![AttackPriorityInfo::new(b"")],
        ..ScriptEngine::default()
    };
    for side in sides {
        let Some(side) = side else {
            engine.sides.push(SideScripts::default());
            continue;
        };
        let mut scripts = SideScripts {
            has_list: true,
            scripts: side.scripts.iter().map(running).collect(),
            groups: side
                .groups
                .iter()
                .map(|group| RunningGroup {
                    name: group.name.clone(),
                    active: group.is_active,
                    is_subroutine: group.is_subroutine,
                    scripts: group.scripts.iter().map(running).collect(),
                })
                .collect(),
        };
        for script in &mut scripts.scripts {
            check_conditions_for_team_names(teams, name_keys, random, script);
        }
        for group in &mut scripts.groups {
            for script in &mut group.scripts {
                check_conditions_for_team_names(teams, name_keys, random, script);
            }
        }
        engine.sides.push(scripts);
    }
    Box::new(engine)
}

/// `ScriptEngine::newMap` for a staged game. This is a deliberate
/// compatibility decision, not retail's mapping: the original sets
/// `m_currentPlayer = ThePlayerList->getNthPlayer(i)` by side index
/// (`reference/ea-ScriptEngine.cpp:5578-5595`), while this resolves each
/// side's `playerName` through the player list. Retail's player list also
/// starts with the neutral player and skips the neutral side
/// (`reference/ea-PlayerList.cpp:129-151`); a skirmish start stages the live
/// sides as civilian, slot sides, observer and neutral, so a side's index is
/// not its player's index. A side with no matching player runs with no
/// current player. The sides keep their order, so actions, conditions and
/// random draws stay in the original sequence; for an index-aligned side
/// list (neutral first) the name lookup gives the same players as
/// `getNthPlayer(i)`.
pub fn new_map_for_players(
    teams: &TeamFactory,
    name_keys: &mut NameKeyGenerator,
    random: &mut Random,
    sides: &SidesList,
    players: &PlayerList,
) -> Box<ScriptEngine> {
    let side_scripts: Vec<_> = sides
        .sides
        .iter()
        .map(|side| side.scripts.as_ref())
        .collect();
    let side_players: Vec<_> = sides
        .sides
        .iter()
        .map(|side| {
            let key = name_keys.name_to_key(b"playerName");
            let name = crate::dict::ascii(&side.dict, key).unwrap_or_default();
            let key = name_keys.name_to_key(&name);
            players.find_player_with_name_key(key)
        })
        .collect();
    let mut engine = new_map(teams, name_keys, random, &side_scripts);
    engine.side_players = side_players;
    engine
}

/// [`new_map_for_players`] with the campaign context whose script names
/// alias the local player. The original reads this from
/// `TheCampaignManager`'s current campaign
/// (`reference/ea-ScriptEngine.cpp:5805`, `:5834`, `:5959`); the caller
/// passes `Campaign::isChallengeCampaign` instead. Without a challenge,
/// `ThePlayer` and `teamThePlayer` stay ordinary names.
pub fn new_map_for_campaign(
    teams: &TeamFactory,
    name_keys: &mut NameKeyGenerator,
    random: &mut Random,
    sides: &SidesList,
    players: &PlayerList,
    challenge: bool,
) -> Box<ScriptEngine> {
    let mut engine = new_map_for_players(teams, name_keys, random, sides, players);
    engine.challenge = challenge;
    engine
}

/// `checkConditionsForTeamNames`: a delay on evaluation is offset by a
/// random number of frames. If its conditions speak of a team, it is the
/// one defined many times if any (the first such, or the last singleton).
fn check_conditions_for_team_names(
    teams: &TeamFactory,
    name_keys: &mut NameKeyGenerator,
    random: &mut Random,
    script: &mut RunningScript,
) {
    script.frame_to_evaluate = if script.script.delay_evaluation_seconds > 0 {
        random.inclusive_i32(0, 2 * LOGICFRAMES_PER_SECOND as i32) as u32
    } else {
        0
    };
    let (mut singleton_name, mut multi_name) = (Vec::new(), Vec::new());
    for term in &script.script.or_conditions {
        for condition in term {
            for p in &condition.parameters {
                if p.parameter_type != parameter::TEAM {
                    continue;
                }
                let Some(proto) = teams.find_team_prototype(&p.string, name_keys) else {
                    continue;
                };
                let proto = &teams.prototypes[proto];
                if proto.is_singleton || proto.template.max_instances < 2 {
                    singleton_name.clone_from(&p.string);
                } else if multi_name.is_empty() {
                    multi_name.clone_from(&p.string);
                }
            }
        }
    }
    if !multi_name.is_empty() {
        script.condition_team_name = multi_name;
    } else if !singleton_name.is_empty() {
        script.condition_team_name = singleton_name;
    }
}

/// `createNamedCache`: the objects newest first, so the newest of a name
/// is the one found by it.
fn create_named_cache(list: &mut ObjectList) {
    let named: Vec<usize> = list
        .registered
        .iter()
        .rev()
        .copied()
        .filter(|&o| !list.objects[o].name.is_empty())
        .collect();
    for object in named {
        let name = list.objects[object].name.clone();
        engine(list).named.entry(name).or_insert(Some(object));
    }
}

/// `notifyOfObjectDestruction`: its name is remembered, without it.
pub(crate) fn notify_of_object_destruction(list: &mut ObjectList, object: usize) {
    let name = list.objects[object].name.clone();
    let Some(e) = &mut list.scripts else {
        return;
    };
    if !name.is_empty() {
        if let Some(entry) = e.named.get_mut(&name) {
            if *entry == Some(object) {
                *entry = None;
            }
        }
    }
    if e.calling_object == Some(object) {
        e.calling_object = None;
    }
    if e.condition_object == Some(object) {
        e.condition_object = None;
    }
}

/// `addObjectToCache`: a name once dead goes to its new object. A name in
/// use is kept by its object.
pub(crate) fn add_object_to_cache(list: &mut ObjectList, object: usize) {
    let name = list.objects[object].name.clone();
    let Some(e) = &mut list.scripts else {
        return;
    };
    if name.is_empty() {
        return;
    }
    let entry = e.named.entry(name).or_insert(None);
    if entry.is_none() {
        *entry = Some(object);
    }
}

/// The name a script gives a new object: `transferObjectName` if the name
/// has been used, else `addObjectToCache`. A transfer's indicator color is
/// the client's.
pub(crate) fn name_new_object(list: &mut ObjectList, object: usize) {
    let name = list.objects[object].name.clone();
    if let Some(e) = &mut list.scripts {
        e.named.insert(name, Some(object));
    }
}

/// `ScriptEngine::transferObjectName`: the name now means this object, which
/// gives up any it had.
pub(crate) fn transfer_object_name(list: &mut ObjectList, name: &[u8], object: usize) {
    if name.is_empty() {
        return;
    }
    let old = std::mem::replace(&mut list.objects[object].name, name.to_vec());
    if let Some(e) = &mut list.scripts {
        if !old.is_empty() {
            e.named.remove(old.as_slice());
        }
        e.named.insert(name.to_vec(), Some(object));
    }
}

/// `getUnitNamed`.
pub fn unit_named(list: &ObjectList, name: &[u8]) -> Option<usize> {
    let e = list.scripts.as_ref().expect("the script engine");
    if name == THIS_OBJECT {
        return e.calling_object.or(e.condition_object);
    }
    e.named.get(name).copied().flatten()
}

/// `isUsingAirborneLocomotor() && isAboveTerrainOrWater()`: whether the
/// object a tactical view's camera follows (`LOCK_FOLLOW`) flies, so that
/// the camera turns with it. Above water the height is the water's.
pub fn is_flying(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> io::Result<bool> {
    if !crate::ai::mood::is_using_airborne_locomotor(list, ctx, object) {
        return Ok(false);
    }
    let [x, y, z] = list.objects[object].position;
    let water = match ctx.terrain {
        Some(t) if t.is_underwater(x, y)? => t.water_height(x, y)?,
        _ => None,
    };
    let above = match water {
        Some(water) => z - water,
        None => crate::ai::height_above_terrain(list, ctx, object)?,
    };
    Ok(above > 0.0)
}

/// `didUnitExist`: known by that name, and gone.
pub(crate) fn did_unit_exist(list: &ObjectList, name: &[u8]) -> bool {
    let e = list.scripts.as_ref().expect("the script engine");
    e.named.get(name).is_some_and(Option::is_none)
}

/// `getTeamNamed`: this team, or by name the one running the script,
/// then a prototype's newest instance, a singleton's only when active. In a
/// challenge game `teamThePlayer` is the local player's default team
/// (`reference/ea-ScriptEngine.cpp:5957-5963`); otherwise it is an ordinary
/// name.
pub(crate) fn team_named(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
) -> Option<usize> {
    let e = list.scripts.as_ref().expect("the script engine");
    if name == TEAM_THE_PLAYER && e.challenge {
        return ctx.players.players[ctx.players.local].default_team;
    }
    if name == THIS_TEAM {
        return e.calling_team.or(e.condition_team);
    }
    for team in [e.calling_team, e.condition_team].into_iter().flatten() {
        let proto = ctx.teams.teams[team].prototype;
        if ctx.teams.prototypes[proto].name == name {
            return Some(team);
        }
    }
    let proto = ctx.teams.find_team_prototype(name, ctx.name_keys)?;
    let proto = &ctx.teams.prototypes[proto];
    let first = proto.instances.first().copied()?;
    if proto.is_singleton && !ctx.teams.teams[first].active {
        return None;
    }
    Some(first)
}

/// `getPlayerFromAsciiString`. In a challenge game `ThePlayer` is the local
/// player (`reference/ea-ScriptEngine.cpp:5832-5838`); otherwise it is an
/// ordinary name.
pub(crate) fn player_named(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
) -> Option<usize> {
    let e = list.scripts.as_ref().expect("the script engine");
    if name == LOCAL_PLAYER || (name == THE_PLAYER && e.challenge) {
        return Some(ctx.players.local);
    }
    if name == THIS_PLAYER {
        return e.current_player;
    }
    if name == THIS_PLAYER_ENEMY {
        return skirmish_enemy_player(list, ctx);
    }
    let key = ctx.name_keys.name_to_key(name);
    ctx.players.find_player_with_name_key(key)
}

/// `getSkirmishEnemyPlayer`: the current player's enemy, else the first
/// human. In a challenge game a human whose player name key is `ThePlayer`
/// is skipped (`reference/ea-ScriptEngine.cpp:5803-5827`).
pub(crate) fn skirmish_enemy_player(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> Option<usize> {
    let e = list.scripts.as_ref().expect("the script engine");
    let player = e.current_player?;
    let challenge = e.challenge;
    // `m_currentPlayer->getCurrentEnemy()`: a skirmish player's
    // `getAiEnemy` looks for a new enemy when five seconds have passed.
    if let Some(enemy) = crate::ai_player::current_enemy(list, ctx, player) {
        return Some(enemy);
    }
    let mut enemy = None;
    for i in 0..ctx.players.player_count {
        enemy = Some(i);
        if ctx.players.players[i].player_type == crate::player::PlayerType::Human {
            if challenge
                && ctx
                    .name_keys
                    .key_to_name(ctx.players.players[i].name_key)
                    .is_some_and(|name| name == THE_PLAYER)
            {
                // The original's `continue` skips `enemy = NULL`, so a
                // skipped dummy that is the last player is still returned.
                continue;
            }
            return enemy;
        }
        enemy = None;
    }
    enemy
}

/// `ScriptEngine::debugVictory`, which the client's `DEMO_WIN` key
/// (`MSG_META_DEBUG_WIN`) runs: a new `VICTORY` action executed at once.
pub fn debug_victory(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    if list.scripts.is_none() {
        return Ok(());
    }
    let victory = ScriptAction {
        action_type: action::VICTORY,
        parameters: Vec::new(),
    };
    crate::script_actions::execute_action(list, ctx, &victory)
}

/// `ScriptEngine::update`. A game ending only counts down. Timers count
/// down to -1 and stop, then each side's scripts and groups run in turn;
/// subroutines only when called. Sequential scripts and team states follow.
pub fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    if list.scripts.is_none() {
        return Ok(());
    }
    if engine(list).first_update {
        create_named_cache(list);
    }
    let script_started = crate::frame_profile::enabled().then(std::time::Instant::now);
    let e = engine(list);
    e.first_update = false;
    if e.end_game_timer > 0 {
        e.end_game_timer -= 1;
    }
    if e.end_game_timer >= 0 {
        return Ok(());
    }
    for counter in &mut e.counters {
        if counter.is_countdown_timer && counter.value >= 0 {
            counter.value -= 1;
        }
    }
    for side in 0..engine(list).sides.len() {
        let player = engine(list).player_for_side(side);
        engine(list).current_player = player;
        for script in 0..engine(list).sides[side].scripts.len() {
            let at = ScriptAt {
                side,
                group: None,
                script,
            };
            if !script_at(list, at).script.is_subroutine {
                execute_script(list, ctx, at)?;
            }
        }
        for group in 0..engine(list).sides[side].groups.len() {
            execute_group(list, ctx, side, group, false)?;
        }
        engine(list).current_player = None;
    }
    if let Some(started) = script_started {
        crate::frame_profile::module(|| "script-sides".to_owned(), started);
    }
    let started = crate::frame_profile::enabled().then(std::time::Instant::now);
    update_team_states(list, ctx)?;
    if let Some(started) = started {
        crate::frame_profile::module(|| "script-team-states".to_owned(), started);
    }
    let started = crate::frame_profile::enabled().then(std::time::Instant::now);
    let result = evaluate_and_progress_all_sequential_scripts(list, ctx);
    if let Some(started) = started {
        crate::frame_profile::module(|| "script-sequential".to_owned(), started);
    }
    result
}

/// `appendSequentialScript`: after whatever else its team or object has, or
/// as a new one. It starts again, with nothing to follow.
pub(crate) fn append_sequential_script(list: &mut ObjectList, script: &SequentialScript) {
    let mut new = script.clone();
    new.next = None;
    new.current_instruction = -1;
    let scripts = &mut engine(list).sequential_scripts;
    let found = scripts.iter_mut().find(|s| {
        (script.object != crate::object::INVALID_ID && script.object == s.object)
            || (script.team.is_some() && script.team == s.team)
    });
    let Some(mut last) = found else {
        scripts.push(new);
        return;
    };
    while last.next.is_some() {
        last = last.next.as_mut().expect("just checked");
    }
    last.next = Some(Box::new(new));
}

/// `cleanupSequentialScript`: without danglers those to follow take its place.
fn cleanup_sequential_script(list: &mut ObjectList, at: usize, clean_danglers: bool) {
    let scripts = &mut engine(list).sequential_scripts;
    match scripts[at].next.take() {
        Some(next) if !clean_danglers => scripts[at] = *next,
        _ => {
            scripts.remove(at);
        }
    }
}

/// `removeAllSequentialScripts` of an object.
pub(crate) fn remove_all_object_sequential_scripts(list: &mut ObjectList, object: usize) {
    let id = list.objects[object].id;
    let mut at = 0;
    while at < engine(list).sequential_scripts.len() {
        if engine(list).sequential_scripts[at].object == id {
            cleanup_sequential_script(list, at, true);
        } else {
            at += 1;
        }
    }
}

/// `notifyOfTeamDestruction`, which also removes a team's sequential scripts.
pub(crate) fn notify_of_team_destruction(list: &mut ObjectList, team: usize) {
    if list.scripts.is_none() {
        return;
    }
    let mut at = 0;
    while at < engine(list).sequential_scripts.len() {
        if engine(list).sequential_scripts[at].team == Some(team) {
            cleanup_sequential_script(list, at, true);
        } else {
            at += 1;
        }
    }
    let e = engine(list);
    if e.calling_team == Some(team) {
        e.calling_team = None;
    }
    if e.condition_team == Some(team) {
        e.condition_team = None;
    }
}

/// `setSequentialTimer` of the first script of an object or a team.
pub(crate) fn set_sequential_timer(
    list: &mut ObjectList,
    object: Option<usize>,
    team: Option<usize>,
    frames: i32,
) {
    let id = object.map(|o| list.objects[o].id);
    let found = engine(list)
        .sequential_scripts
        .iter_mut()
        .find(|s| match (id, team) {
            (Some(id), _) => s.object == id,
            (_, Some(_)) => s.team == team,
            _ => false,
        });
    if let Some(script) = found {
        script.frames_to_wait = frames;
    }
}

/// The last AI module of an object (`getAIUpdateInterface`).
fn last_ai_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, crate::module::ModuleState::Ai(_)))
}

/// `AIGroup::isIdle` of a team: each member with an AI idle or dead. The
/// virtual `isIdle` answers as of the call: a landed Chinook whose riders
/// were told to stop entering since its own update is idle at once
/// (`ChinookAIUpdate::isIdle` asks `hasObjectsWantingToEnterOrExit`).
fn team_is_idle(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> bool {
    ctx.teams.teams[team].members.iter().all(|&member| {
        list.objects[member].effectively_dead
            || last_ai_module(list, member)
                .is_none_or(|module| crate::ai::is_idle_now(list, member, module))
    })
}

/// `getAIUpdateInterface`, and whether it is idle (as of now, as
/// [`team_is_idle`]).
fn object_ai_is_idle(list: &ObjectList, object: usize) -> Option<bool> {
    last_ai_module(list, object).map(|module| crate::ai::is_idle_now(list, object, module))
}

/// `AIGroup::isGroupAiDead` of a team. A group holds only members with an AI,
/// structures and what is always selectable.
fn team_is_dead(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> bool {
    ctx.teams.teams[team].members.iter().all(|&member| {
        let o = &list.objects[member];
        let thing = &ctx.things.templates[o.template];
        o.effectively_dead
            || !(object_ai_is_idle(list, member).is_some()
                || kind_of!(thing, "STRUCTURE")
                || kind_of!(thing, "ALWAYS_SELECTABLE"))
    })
}

/// `evaluateTeamIsContained`: each member inside something, and at least one
/// to ask of; or any.
fn team_is_contained(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    team: usize,
    all: bool,
) -> bool {
    let members = &ctx.teams.teams[team].members;
    let inside = |&member: &usize| list.objects[member].contained_by.is_some();
    if all {
        !members.is_empty() && members.iter().all(inside)
    } else {
        members.iter().any(inside)
    }
}

/// `evaluateAndProgressAllSequentialScripts`.
fn evaluate_and_progress_all_sequential_scripts(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let mut at = 0;
    let mut last_at = usize::MAX;
    let mut spin_count = 0;
    while at < engine(list).sequential_scripts.len() {
        if at == last_at {
            spin_count += 1;
        } else {
            spin_count = 0;
        }
        if spin_count > MAX_SPIN_COUNT {
            at += 1;
            continue;
        }
        last_at = at;
        let seq = &engine(list).sequential_scripts[at];
        let team = seq.team;
        let id = seq.object;
        let obj = list.find(id);
        if obj.is_none() && team.is_none() {
            cleanup_sequential_script(list, at, false);
            continue;
        }
        // Only a skirmish computer is the current player here.
        let player = match (obj, team) {
            (Some(o), _) => Some(crate::upgrade::controlling_player(list, ctx, o)),
            (_, Some(t)) => Some(ctx.teams.prototypes[ctx.teams.teams[t].prototype].owner),
            _ => None,
        };
        let skirmish = player.filter(|&p| {
            ctx.players.players[p]
                .ai
                .as_ref()
                .is_some_and(|ai| ai.kind == crate::player::AiKind::Skirmish)
        });
        engine(list).current_player = skirmish;
        // `updateSequentialScripts` creates a group for a team before the
        // idle check, whether or not the instruction is ready
        // (`reference/.../ScriptEngine.cpp:7933-7938`).
        if let Some(team) = team {
            list.create_team_ai_group(ctx, team);
        }
        let ai_idle = obj.and_then(|o| object_ai_is_idle(list, o));
        let mut advanced = false;
        // A team's group exists even when empty; an object needs its AI.
        if ai_idle.is_some() || team.is_some() {
            let idle = ai_idle == Some(true) || team.is_some_and(|t| team_is_idle(list, ctx, t));
            let wait = engine(list).sequential_scripts[at].frames_to_wait;
            if crate::trace::wants_scripts(ctx.frame) {
                let seq = &engine(list).sequential_scripts[at];
                eprintln!(
                    "T {} 0 seq team {:?} obj {} {} at {} wait {} idle {} loop {}",
                    ctx.frame,
                    team,
                    id,
                    String::from_utf8_lossy(&seq.script.name),
                    seq.current_instruction,
                    wait,
                    idle,
                    seq.times_to_loop
                );
            }
            if (idle && wait < 1) || wait == 0 {
                let seq = &mut engine(list).sequential_scripts[at];
                if seq.dont_advance_instruction {
                    seq.dont_advance_instruction = false;
                } else {
                    seq.current_instruction += 1;
                }
                let instruction = seq.current_instruction as usize;
                let script = Rc::clone(&seq.script);
                if let Some(action) = script.actions.get(instruction) {
                    let e = engine(list);
                    e.condition_team = team;
                    e.condition_object = obj;
                    e.sequential_scripts[at].frames_to_wait = -1;
                    let wait_all = action.action_type == action::TEAM_WAIT_FOR_NOT_CONTAINED_ALL;
                    if action.action_type == action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_ALL {
                        if !crate::script_conditions::skirmish_command_button_is_ready(
                            list,
                            ctx,
                            &action.parameters[1].string,
                            &action.parameters[2].string,
                            true,
                        )? {
                            engine(list).sequential_scripts[at].dont_advance_instruction = true;
                        }
                    } else if action.action_type
                        == action::SKIRMISH_WAIT_FOR_COMMANDBUTTON_AVAILABLE_PARTIAL
                    {
                        if !crate::script_conditions::skirmish_command_button_is_ready(
                            list,
                            ctx,
                            &action.parameters[1].string,
                            &action.parameters[2].string,
                            false,
                        )? {
                            engine(list).sequential_scripts[at].dont_advance_instruction = true;
                        }
                    } else if wait_all
                        || action.action_type == action::TEAM_WAIT_FOR_NOT_CONTAINED_PARTIAL
                    {
                        let named = team_named(list, ctx, &action.parameters[0].string);
                        if named.is_some_and(|t| team_is_contained(list, ctx, t, wait_all)) {
                            engine(list).sequential_scripts[at].dont_advance_instruction = true;
                        }
                    } else {
                        let started = crate::frame_profile::enabled().then(std::time::Instant::now);
                        execute_actions(list, ctx, std::slice::from_ref(action))?;
                        if let Some(started) = started {
                            let kind = action.action_type;
                            crate::frame_profile::module(|| format!("seq-action:{kind}"), started);
                        }
                    }
                    // The action may have changed the scripts themselves.
                    let same = engine(list)
                        .sequential_scripts
                        .get(at)
                        .is_some_and(|s| s.team == team && s.object == id);
                    if !same {
                        continue;
                    }
                    if engine(list).sequential_scripts[at].dont_advance_instruction {
                        at += 1;
                        continue;
                    }
                    // After executing an action the original rebuilds a team
                    // group for the readiness test
                    // (`reference/.../ScriptEngine.cpp:8019-8022`).
                    if let Some(team) = team {
                        list.create_team_ai_group(ctx, team);
                    }
                    let team_idle = team.is_some_and(|t| team_is_idle(list, ctx, t));
                    if obj.and_then(|o| object_ai_is_idle(list, o)) == Some(true) || team_idle {
                        // As if advanced, to allow several checks this frame.
                        advanced = true;
                    }
                    if advanced {
                        let dead = obj.is_some_and(|o| list.objects[o].effectively_dead)
                            || team.is_some_and(|t| team_is_dead(list, ctx, t));
                        if dead {
                            cleanup_sequential_script(list, at, true);
                            continue;
                        }
                    }
                } else {
                    let seq = &mut engine(list).sequential_scripts[at];
                    if seq.times_to_loop != 0 {
                        if seq.times_to_loop != -1 {
                            seq.times_to_loop -= 1;
                        }
                        seq.frames_to_wait = -1;
                        let again = seq.clone();
                        append_sequential_script(list, &again);
                    }
                    cleanup_sequential_script(list, at, false);
                    advanced = true;
                }
            } else if wait > 0 {
                engine(list).sequential_scripts[at].frames_to_wait -= 1;
            }
        }
        if !advanced {
            at += 1;
        }
    }
    engine(list).current_player = None;
    Ok(())
}

/// `ThePlayerList->updateTeamStates`: each team's state, then each
/// prototype's empty teams go, but for singletons, default teams and those
/// not yet active.
fn update_team_states(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    for player in 0..ctx.players.players.len() {
        for proto in ctx.players.players[player].team_prototypes.clone() {
            for team in ctx.teams.prototypes[proto].instances.clone() {
                update_team_state(list, ctx, team)?;
            }
            let default_team = ctx.players.players[player].default_team;
            let singleton = ctx.teams.prototypes[proto].is_singleton;
            let teams = &ctx.teams.teams;
            let keep = |&team: &usize| {
                !teams[team].members.is_empty()
                    || singleton
                    || default_team == Some(team)
                    || !teams[team].active
            };
            let gone: Vec<usize> = ctx.teams.prototypes[proto]
                .instances
                .iter()
                .copied()
                .filter(|team| !keep(team))
                .collect();
            ctx.teams.prototypes[proto].instances.retain(keep);
            for team in gone {
                notify_of_team_destruction(list, team);
                crate::ai_team::pre_team_destroy(ctx, team);
            }
        }
    }
    Ok(())
}

/// `Team::updateState`.
fn update_team_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
) -> io::Result<()> {
    list.teams_entered_or_exited.remove(&team);
    if !ctx.teams.teams[team].active {
        return Ok(());
    }
    let info = ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .template
        .clone();
    if ctx.teams.teams[team].created {
        ctx.teams.teams[team].created = false;
        run_script(list, ctx, &info.script_on_create, team)?;
        if !info.script_on_destroyed.is_empty() {
            let t = &mut ctx.teams.teams[team];
            t.cur_units += t.members.len() as i32;
            // `m_destroyThreshold = m_curUnits - (m_curUnits *
            // m_destroyedThreshold)`: the difference is a Real, truncated
            // only as it is stored (`reference/ea-Team.cpp:1830`).
            let cur = t.cur_units as f32;
            let threshold = (cur - cur * info.destroyed_threshold) as i32;
            t.destroy_threshold = threshold.min(t.cur_units - 1).max(0);
        }
    }
    if ctx.teams.teams[team].check_enemy_sighted {
        let t = &mut ctx.teams.teams[team];
        t.prev_see_enemy = t.see_enemy;
        t.see_enemy = false;
        let mut any_alive = false;
        for member in t.members.clone() {
            if list.objects[member].effectively_dead {
                continue;
            }
            any_alive = true;
            let off_map = list.objects[member].off_map;
            let range = list.objects[member].vision_range;
            let enemy = partition::closest_object_by_center(list, member, range, |them| {
                let o = &list.objects[them];
                Ok(
                    relationship(list, ctx, member, them) == Relationship::Enemies
                        && !o.effectively_dead
                        && o.off_map == off_map,
                )
            })?;
            if enemy.is_some() {
                ctx.teams.teams[team].see_enemy = true;
                break;
            }
        }
        let t = &ctx.teams.teams[team];
        if any_alive && t.prev_see_enemy != t.see_enemy {
            let script = if t.see_enemy {
                &info.script_on_enemy_sighted
            } else {
                &info.script_on_all_clear
            };
            run_script(list, ctx, script, team)?;
        }
    }
    if !info.script_on_destroyed.is_empty() {
        let t = &mut ctx.teams.teams[team];
        let previous = t.cur_units;
        t.cur_units = t
            .members
            .iter()
            .filter(|&&m| !list.objects[m].effectively_dead)
            .count() as i32;
        if t.cur_units != previous && t.cur_units <= t.destroy_threshold {
            t.destroy_threshold = -1;
            run_script(list, ctx, &info.script_on_destroyed, team)?;
        }
    }
    if !info.script_on_idle.is_empty() {
        let (mut idle, mut any_alive) = (true, false);
        for &member in &ctx.teams.teams[team].members {
            if list.objects[member].effectively_dead {
                continue;
            }
            let Some(module) = crate::pathfind::ai_module(list, member) else {
                continue;
            };
            if !matches!(
                list.objects[member].modules[module].state,
                crate::module::ModuleState::Ai(_)
            ) {
                continue;
            }
            any_alive = true;
            idle &= crate::ai::is_idle_now(list, member, module);
        }
        let was_idle = ctx.teams.teams[team].was_idle;
        if any_alive && idle && was_idle {
            run_script(list, ctx, &info.script_on_idle, team)?;
        }
        ctx.teams.teams[team].was_idle = idle;
    }
    Ok(())
}

/// `runScript`: for a team, as its controlling player. A script run this
/// way must be a subroutine.
pub(crate) fn run_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
) -> io::Result<()> {
    if list.scripts.is_none() || name.is_empty() || name == NONE_STRING {
        return Ok(());
    }
    let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    let e = engine(list);
    let saved = (e.current_player, e.calling_team);
    e.calling_team = Some(team);
    e.condition_team = None;
    e.current_player = Some(owner);
    let result = call_subroutine(list, ctx, name);
    let e = engine(list);
    (e.current_player, e.calling_team) = saved;
    result
}

/// `runObjectScript`: for an object. A script run this way must be a
/// subroutine.
pub(crate) fn run_object_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    object: usize,
) -> io::Result<()> {
    if list.scripts.is_none() || name.is_empty() || name == NONE_STRING {
        return Ok(());
    }
    let saved = engine(list).calling_object;
    engine(list).calling_object = Some(object);
    let result = call_subroutine(list, ctx, name);
    engine(list).calling_object = saved;
    result
}

/// `executeScripts` of a group, inactive ones not run; subroutine groups
/// run only when called.
fn execute_group(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    side: usize,
    group: usize,
    called: bool,
) -> io::Result<()> {
    let g = &engine(list).sides[side].groups[group];
    if !g.active || (g.is_subroutine && !called) {
        return Ok(());
    }
    for script in 0..engine(list).sides[side].groups[group].scripts.len() {
        let at = ScriptAt {
            side,
            group: Some(group),
            script,
        };
        if !script_at(list, at).script.is_subroutine {
            execute_script(list, ctx, at)?;
        }
    }
    Ok(())
}

/// `findScriptByName`, for what it holds.
pub(crate) fn find_script_by_name(list: &mut ObjectList, name: &[u8]) -> Option<Rc<Script>> {
    let at = find_script(list, name)?;
    Some(Rc::clone(&script_at(list, at).script))
}

fn script_at(list: &mut ObjectList, at: ScriptAt) -> &mut RunningScript {
    let side = &mut engine(list).sides[at.side];
    match at.group {
        Some(group) => &mut side.groups[group].scripts[at.script],
        None => &mut side.scripts[at.script],
    }
}

/// `executeScript`: an inactive one, one not of the difficulty of its
/// player or the game (normal unless the game chose otherwise, which is not
/// ported), and one not yet due does nothing. One with a team in its
/// conditions runs for each instance if there are any.
fn execute_script(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    at: ScriptAt,
) -> io::Result<()> {
    let started = crate::frame_profile::enabled().then(std::time::Instant::now);
    let result = execute_script_body(list, ctx, at);
    if let Some(started) = started {
        crate::frame_profile::module(
            || {
                format!(
                    "script:{}",
                    String::from_utf8_lossy(&script_at(list, at).script.name)
                )
            },
            started,
        );
    }
    result
}

fn execute_script_body(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    at: ScriptAt,
) -> io::Result<()> {
    // `executeScript`: the side's player difficulty, else the engine's
    // global one (`reference/ea-ScriptEngine.cpp:6958-6976`), selects the
    // easy/normal/hard flag the script must carry.
    let difficulty = {
        let engine = engine(list);
        let mut difficulty = engine.global_difficulty;
        if let Some(player) = engine.current_player {
            if let Some(player) = ctx.players.players.get(player) {
                difficulty = player.ai.as_ref().map_or(difficulty, |ai| ai.difficulty);
            }
        }
        difficulty
    };
    let s = script_at(list, at);
    if !s.active {
        return Ok(());
    }
    let script = Rc::clone(&s.script);
    let (frame_to_evaluate, team_name) = (s.frame_to_evaluate, s.condition_team_name.clone());
    let matches_difficulty = match difficulty {
        0 => script.easy,
        2 => script.hard,
        _ => script.normal,
    };
    if !matches_difficulty || ctx.frame < frame_to_evaluate {
        return Ok(());
    }
    if script.delay_evaluation_seconds > 0 {
        script_at(list, at).frame_to_evaluate =
            ctx.frame + script.delay_evaluation_seconds as u32 * LOGICFRAMES_PER_SECOND;
    }
    let saved = engine(list).condition_team;
    let instances = if team_name.is_empty() {
        Vec::new()
    } else {
        ctx.teams
            .find_team_prototype(&team_name, ctx.name_keys)
            .map_or_else(Vec::new, |proto| {
                ctx.teams.prototypes[proto].instances.clone()
            })
    };
    if instances.is_empty() {
        engine(list).condition_team = None;
        if evaluate_conditions(list, ctx, &script, None)? {
            trace_run(ctx.frame, &script, None);
            execute_actions(list, ctx, &script.actions)?;
            if script.is_one_shot {
                script_at(list, at).active = false;
            }
        } else if !script.false_actions.is_empty() {
            execute_actions(list, ctx, &script.false_actions)?;
            if script.is_one_shot {
                script_at(list, at).active = false;
            }
        }
    } else {
        for team in instances {
            engine(list).condition_team = Some(team);
            if evaluate_conditions(list, ctx, &script, Some(team))? {
                trace_run(ctx.frame, &script, Some(team));
                execute_actions(list, ctx, &script.actions)?;
                if script.is_one_shot {
                    script_at(list, at).active = false;
                }
            } else if !script.false_actions.is_empty() {
                // Unlike the instanceless case, a one-shot stays active.
                execute_actions(list, ctx, &script.false_actions)?;
            }
        }
    }
    engine(list).condition_team = saved;
    Ok(())
}

/// `IRON_DUNES_TRACE_SCRIPTS`: the script whose true actions run.
fn trace_run(frame: u32, script: &Script, team: Option<usize>) {
    if crate::trace::wants_scripts(frame) {
        eprintln!(
            "T {frame} 0 run {} team {team:?}",
            String::from_utf8_lossy(&script.name)
        );
    }
}

/// `evaluateConditions`: with the calling team and its controlling player
/// (else the current one) latched, the or of ands, an empty and passed
/// over, none true being false. Each stops at its first false.
/// `evaluateConditions` of a team's production script, for its player.
pub(crate) fn evaluate_conditions_for_player(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    script: &Script,
    player: usize,
) -> io::Result<bool> {
    let saved = (engine(list).calling_team, engine(list).current_player);
    let e = engine(list);
    e.calling_team = None;
    e.current_player = Some(player);
    let result = evaluate_terms(list, ctx, script);
    let e = engine(list);
    (e.calling_team, e.current_player) = saved;
    result
}

/// `friend_executeAction`: the actions, for a team and its player.
pub(crate) fn friend_execute_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    actions: &[ScriptAction],
    team: usize,
) -> io::Result<()> {
    let saved = (engine(list).calling_team, engine(list).current_player);
    let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    let e = engine(list);
    e.calling_team = Some(team);
    e.current_player = Some(owner);
    let result = execute_actions(list, ctx, actions);
    let e = engine(list);
    (e.calling_team, e.current_player) = saved;
    result
}

fn evaluate_conditions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    script: &Script,
    team: Option<usize>,
) -> io::Result<bool> {
    let saved = (engine(list).calling_team, engine(list).current_player);
    let e = engine(list);
    e.calling_team = team;
    if let Some(team) = team {
        let proto = ctx.teams.teams[team].prototype;
        e.current_player = Some(ctx.teams.prototypes[proto].owner);
    }
    let result = evaluate_terms(list, ctx, script);
    let e = engine(list);
    (e.calling_team, e.current_player) = saved;
    result
}

fn evaluate_terms(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    script: &Script,
) -> io::Result<bool> {
    for term in &script.or_conditions {
        if term.is_empty() {
            continue;
        }
        let mut all = true;
        for c in term {
            if !evaluate_condition(list, ctx, c)? {
                all = false;
                break;
            }
        }
        if all {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `evaluateCondition`.
fn evaluate_condition(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    c: &iron_dunes_map::script::Condition,
) -> io::Result<bool> {
    match c.condition_type {
        condition::CONDITION_FALSE => Ok(false),
        condition::CONDITION_TRUE => Ok(true),
        condition::COUNTER => {
            let have = engine(list).counter_mut(&c.parameters[0].string).value;
            let value = c.parameters[2].int;
            Ok(compare(c.parameters[1].int, have, value))
        }
        condition::FLAG => {
            // UI interactions (hooks by name) are the client's.
            Ok((c.parameters[1].int != 0) == *engine(list).flag_mut(&c.parameters[0].string))
        }
        condition::TIMER_EXPIRED => {
            let counter = engine(list).counter_mut(&c.parameters[0].string);
            Ok(counter.is_countdown_timer && counter.value < 1)
        }
        _ => crate::script_conditions::evaluate_condition(list, ctx, c),
    }
}

/// `Parameter`'s comparisons.
pub(crate) fn compare(comparison: i32, have: i32, value: i32) -> bool {
    match comparison {
        0 => have < value,
        1 => have <= value,
        2 => have == value,
        3 => have >= value,
        4 => have > value,
        5 => have != value,
        _ => false,
    }
}

impl ScriptEngine {
    /// A counter's value by name, if it has been used.
    pub fn counter(&self, name: &[u8]) -> Option<i32> {
        let at = *self.counter_at.get(name)?;
        Some(self.counters[at].value)
    }

    /// A flag by name, if it has been used.
    pub fn flag(&self, name: &[u8]) -> Option<bool> {
        let at = *self.flag_at.get(name)?;
        Some(self.flags[at].1)
    }

    /// `allocateCounter`: the counter by that name, made if new. Retail's
    /// `m_counters` holds `MAX_COUNTERS` with slot 0 unnamed, so once 255
    /// are named it returns 0 for any other name (`ScriptEngine.cpp:6130`):
    /// those all share `spare_counter`.
    fn counter_mut(&mut self, name: &[u8]) -> &mut Counter {
        if let Some(&at) = self.counter_at.get(name) {
            return &mut self.counters[at];
        }
        if self.counters.len() + 1 >= MAX_COUNTERS {
            return &mut self.spare_counter;
        }
        let at = self.counters.len();
        self.counters.push(Counter {
            name: name.to_vec(),
            ..Counter::default()
        });
        self.counter_at.insert(name.to_vec(), at);
        &mut self.counters[at]
    }

    /// `allocateFlag`: the flag by that name, made if new; past
    /// `MAX_FLAGS` - 1 named ones, slot 0 (`spare_flag`), as for counters.
    fn flag_mut(&mut self, name: &[u8]) -> &mut bool {
        if let Some(&at) = self.flag_at.get(name) {
            return &mut self.flags[at].1;
        }
        if self.flags.len() + 1 >= MAX_FLAGS {
            return &mut self.spare_flag.1;
        }
        let at = self.flags.len();
        self.flags.push((name.to_vec(), false));
        self.flag_at.insert(name.to_vec(), at);
        &mut self.flags[at].1
    }
}

/// `REAL_TO_INT_CEIL(ConvertDurationFromMsecsToFrames(seconds*1000))` as
/// retail compiles it in `setTimer` and `adjustTimer` (0x57c990 and
/// 0x57cb70): the seconds times `LOGICFRAMES_PER_MSEC_REAL` first, then
/// times 1000, each product a float. 97 seconds are 2910 frames this way,
/// not the 2911 of `97000 * 0.03`.
fn seconds_timer_frames(seconds: f32) -> i32 {
    partition::real_to_int_ceil((seconds * LOGICFRAMES_PER_MSEC) * 1000.0)
}

/// `setTimer`: real seconds become frames, rounded up; a random one draws
/// between its two values, as integers.
fn set_timer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    a: &ScriptAction,
    milliseconds: bool,
    random: bool,
) {
    let value = if milliseconds {
        let mut value = a.parameters[1].real;
        if random {
            let high = a.parameters[2].real;
            value = ctx.random.inclusive_i32(value as i32, high as i32) as f32;
        }
        seconds_timer_frames(value)
    } else {
        let mut value = a.parameters[1].int;
        if random {
            value = ctx.random.inclusive_i32(value, a.parameters[2].int);
        }
        value
    };
    let counter = engine(list).counter_mut(&a.parameters[0].string);
    counter.value = value;
    counter.is_countdown_timer = true;
}

/// `findGroup`: across the sides, its side and place.
fn find_group(list: &mut ObjectList, name: &[u8]) -> Option<(usize, usize)> {
    engine(list).sides.iter().enumerate().find_map(|(s, side)| {
        side.groups
            .iter()
            .position(|group| group.name == name)
            .map(|g| (s, g))
    })
}

/// `findScript`: across the sides, those outside groups first.
fn find_script(list: &mut ObjectList, name: &[u8]) -> Option<ScriptAt> {
    for (side, scripts) in engine(list).sides.iter().enumerate() {
        if let Some(script) = scripts.scripts.iter().position(|s| s.script.name == name) {
            return Some(ScriptAt {
                side,
                group: None,
                script,
            });
        }
        for (group, g) in scripts.groups.iter().enumerate() {
            if let Some(script) = g.scripts.iter().position(|s| s.script.name == name) {
                return Some(ScriptAt {
                    side,
                    group: Some(group),
                    script,
                });
            }
        }
    }
    None
}

/// `callSubroutine`: a group by that name, run if a subroutine and active;
/// otherwise a script, run if a subroutine.
fn call_subroutine(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
) -> io::Result<()> {
    if let Some((side, group)) = find_group(list, name) {
        if engine(list).sides[side].groups[group].is_subroutine {
            execute_group(list, ctx, side, group, true)?;
        }
    } else if let Some(at) = find_script(list, name) {
        if script_at(list, at).script.is_subroutine {
            execute_script(list, ctx, at)?;
        }
    }
    Ok(())
}

/// `REALLY_FAR` in ScriptActions.cpp: `100000 * MAP_XY_FACTOR`.
const REALLY_FAR: f32 = 100000.0 * 10.0;

/// The object's AI module, if it has one.
fn ai_module_of(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, crate::module::ModuleState::Ai(_)))
}

/// `executeActions`.
pub(crate) fn execute_actions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    actions: &[ScriptAction],
) -> io::Result<()> {
    for a in actions {
        match a.action_type {
            action::NO_OP => {}
            action::SET_COUNTER => {
                engine(list).counter_mut(&a.parameters[0].string).value = a.parameters[1].int;
            }
            action::INCREMENT_COUNTER => {
                engine(list).counter_mut(&a.parameters[1].string).value += a.parameters[0].int;
            }
            action::DECREMENT_COUNTER => {
                engine(list).counter_mut(&a.parameters[1].string).value -= a.parameters[0].int;
            }
            action::SET_FLAG => {
                *engine(list).flag_mut(&a.parameters[0].string) = a.parameters[1].int != 0;
            }
            action::STOP_TIMER => {
                engine(list)
                    .counter_mut(&a.parameters[0].string)
                    .is_countdown_timer = false;
            }
            action::RESTART_TIMER => {
                let counter = engine(list).counter_mut(&a.parameters[0].string);
                if counter.value > 0 {
                    counter.is_countdown_timer = true;
                }
            }
            action::SET_TIMER => set_timer(list, ctx, a, false, false),
            action::SET_MILLISECOND_TIMER => set_timer(list, ctx, a, true, false),
            action::SET_RANDOM_TIMER => set_timer(list, ctx, a, false, true),
            action::SET_RANDOM_MSEC_TIMER => set_timer(list, ctx, a, true, true),
            action::ADD_TO_MSEC_TIMER | action::SUB_FROM_MSEC_TIMER => {
                let mut value = a.parameters[0].real;
                if a.action_type == action::SUB_FROM_MSEC_TIMER {
                    value = -value;
                }
                engine(list).counter_mut(&a.parameters[1].string).value +=
                    seconds_timer_frames(value);
            }
            action::ENABLE_SCRIPT => {
                let name = &a.parameters[0].string;
                if let Some((side, group)) = find_group(list, name) {
                    engine(list).sides[side].groups[group].active = true;
                }
                if let Some(at) = find_script(list, name) {
                    script_at(list, at).active = true;
                }
            }
            action::DISABLE_SCRIPT => {
                let name = &a.parameters[0].string;
                if let Some(at) = find_script(list, name) {
                    script_at(list, at).active = false;
                }
                if let Some((side, group)) = find_group(list, name) {
                    engine(list).sides[side].groups[group].active = false;
                }
            }
            action::TEAM_INCREASE_PRIORITY | action::TEAM_DECREASE_PRIORITY => {
                // `doTeamIncreasePriority` and `doTeamDecreasePriority`: the
                // named team's prototype, the debug message aside.
                let Some(team) = team_named(list, ctx, &a.parameters[0].string) else {
                    continue;
                };
                let proto = ctx.teams.teams[team].prototype;
                if a.action_type == action::TEAM_INCREASE_PRIORITY {
                    ctx.teams.prototypes[proto].increase_ai_priority_for_success();
                } else {
                    ctx.teams.prototypes[proto].decrease_ai_priority_for_failure();
                }
            }
            action::TEAM_CAPTURE_NEAREST_UNOWNED_FACTION_UNIT => {
                // `doTeamCaptureNearestUnownedFactionUnit`: the team's group
                // center, then the nearest object the affiliation, unmanned
                // and on-map filters allow, and every group member enters it.
                let Some(team) = team_named(list, ctx, &a.parameters[0].string) else {
                    continue;
                };
                // `doTeamCaptureNearestUnownedFactionUnit` creates a group and
                // keeps it (`reference/.../ScriptActions.cpp:5863-5870`).
                let group_id = list.create_team_ai_group(ctx, team);
                let group = list.ai_group_members(group_id);
                let center = crate::ai::group::group_center(list, &group);
                let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
                let Some(goal) =
                    partition::closest_object_to_position(list, center, REALLY_FAR, |other| {
                        let o = &list.objects[other];
                        if o.off_map || o.disabled_mask & crate::physics::DISABLED_UNMANNED == 0 {
                            return Ok(false);
                        }
                        // `PartitionFilterPlayerAffiliation`: the owner's
                        // relationship to the other's team, and an object
                        // its own player controls passes regardless.
                        let other_owner = crate::upgrade::controlling_player(list, ctx, other);
                        let relation = ctx.players.players[owner]
                            .team_relations
                            .get(&o.team)
                            .or_else(|| ctx.players.players[owner].relations.get(&other_owner))
                            .copied()
                            .unwrap_or(Relationship::Neutral);
                        Ok(match relation {
                            Relationship::Enemies | Relationship::Neutral => true,
                            Relationship::Allies => other_owner == owner,
                        })
                    })?
                else {
                    continue;
                };
                for member in group {
                    if let Some(module) = ai_module_of(list, member) {
                        crate::ai::moving::ai_enter(
                            list,
                            ctx,
                            member,
                            module,
                            goal,
                            crate::module::CommandSource::Script,
                        )?;
                    }
                }
            }
            action::CALL_SUBROUTINE => call_subroutine(list, ctx, &a.parameters[0].string)?,
            _ => crate::script_actions::execute_action(list, ctx, a)?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_millisecond_counter_uses_the_almost_one_ceiling() {
        // `REAL_TO_INT_CEIL(ConvertDurationFromMsecsToFrames(1000))`.
        assert_eq!(seconds_timer_frames(1.0), 31);
    }

    #[test]
    fn a_seconds_timer_scales_by_the_frame_rate_before_the_thousand() {
        // 97 * 0.03f rounds below 2.91, so the product stays below 2910
        // and the almost-one ceiling gives 2910 (00-03-45's GLA
        // expansion timer, retail frame 2910).
        assert_eq!(seconds_timer_frames(97.0), 2910);
        assert_eq!(seconds_timer_frames(120.0), 3601);
    }

    #[test]
    fn a_sound_finishes_its_length_after_it_is_first_asked_about() {
        // GC_Stealth: `HAS_FINISHED_SPEECH Taunts_Stealth095` (4720 ms) is
        // first asked on frame 92, so DEFEAT waits for frame 92 + 141.
        let mut list = ObjectList::default();
        list.scripts = Some(Box::default());
        set_audio_length(
            &mut list,
            AudioLengthHook(Rc::new(|name: &[u8]| match name {
                b"Taunt" => 4720.0,
                b"Snipe" => 1230.0,
                _ => 0.0,
            })),
        );
        assert!(!is_audio_complete(&mut list, 92, b"Taunt", true));
        assert!(!is_audio_complete(&mut list, 232, b"Taunt", true));
        // Speech and audio are kept apart.
        assert!(!is_audio_complete(&mut list, 100, b"Taunt", false));
        assert!(is_audio_complete(&mut list, 233, b"Taunt", true));
        // Complete, it is forgotten: asked again, it starts over.
        assert!(!is_audio_complete(&mut list, 234, b"Taunt", true));
        assert_eq!(engine(&mut list).testing_speech, [(b"Taunt".to_vec(), 375)]);
        // 1230 / 33.333332 truncates to 36 frames.
        assert!(!is_audio_complete(&mut list, 0, b"Snipe", false));
        assert!(!is_audio_complete(&mut list, 35, b"Snipe", false));
        assert!(is_audio_complete(&mut list, 36, b"Snipe", false));
        // An unknown sound, or no host, has no length.
        assert!(is_audio_complete(&mut list, 40, b"Other", true));
        engine(&mut list).audio_length = None;
        assert!(is_audio_complete(&mut list, 40, b"Snipe", false));
    }
}
