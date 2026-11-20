// Based on EA's ScriptEngine.cpp (ScriptEngine::xfer, SequentialScript::xfer,
// AttackPriorityInfo::xfer and the xferList helpers), ObjectTypes.cpp
// (ObjectTypes::xfer), Xfer.cpp (xferScienceVec), SidesList.cpp
// (SidesList::xfer) and Scripts.cpp (ScriptList, ScriptGroup and Script
// xfer); see reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CHUNK_ScriptEngine` (`ScriptEngine::xfer` version 5) and
//! `CHUNK_SidesList` (`SidesList::xfer` version 1), with the port's own
//! `CHUNK_IronDunesScripts` for what retail's layouts do not carry.
//!
//! Retail's engine keeps several things the port does not model, all the
//! client's: the close window timer, the screen fade, the completed videos,
//! the UI interactions, the breeze and the music track. A save writes them as retail has them at rest (the values
//! `ScriptEngine::reset` and `newMap` give, the fade finished) and a load
//! reads past them.
//!
//! Retail's layouts are lossy where the port must restore exactly: a
//! sequential script's followers (`m_nextScriptInSequence`) are not
//! saved, nor each script's `m_frameToEvaluate` and condition team, the
//! object counts, the parameters' and conditions' caches, the calling
//! and condition teams and objects, and the special power and science
//! lists' order across players. [`xfer_script_extras`] carries them.
//!
//! The caches the port keys by a condition's or a parameter's address go
//! by that condition's or parameter's place in a walk of every side's
//! scripts, so a snapshot means the same in another process.
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};
use crate::object_xfer::{invalid, version};
use crate::player::MAX_PLAYER_COUNT;
use crate::script_engine::{
    AttackPriorityInfo, ConditionCache, Counter, NamedReveal, RunningScript, ScriptEngine,
    SequentialScript, MAX_COUNTERS, MAX_FLAGS,
};
use oxide_hour_core::xfer::{Coord3D, Xfer, XferMode};
use oxide_hour_map::script::Script;
use std::collections::HashMap;
use std::io;
use std::rc::Rc;

/// `ScriptEngine::xfer`'s current version (`ScriptEngine.cpp:8841`).
pub const SCRIPT_ENGINE_XFER_VERSION: u8 = 5;
/// `MAX_ATTACK_PRIORITIES` (`ScriptEngine.h:218`).
const MAX_ATTACK_PRIORITIES: usize = 256;
/// `TEAM_ID_INVALID`.
const TEAM_ID_INVALID: u32 = 0;
/// `FRAMES_TO_FADE_IN_AT_START` (`ScriptEngine.cpp:135`).
const FRAMES_TO_FADE_IN_AT_START: i32 = 33;
/// `ScriptEngine::TFade::FADE_NONE` (`ScriptEngine.h:225`).
const FADE_NONE: u32 = 0;
/// `PI` as `BaseType.h` has it, a float.
const PI: f32 = std::f32::consts::PI;

/// What a load of `CHUNK_ScriptEngine` leaves for once the engine is back
/// on the list: the sequential scripts by their scripts' names.
#[derive(Debug, Default)]
struct ScriptEnginePending {
    sequential: Vec<(SequentialScript, Vec<u8>)>,
}

/// A script, until a load finds the one named.
fn placeholder_script() -> Rc<Script> {
    Rc::new(Script {
        name: Vec::new(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: false,
        is_one_shot: false,
        easy: false,
        normal: false,
        hard: false,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: Vec::new(),
        actions: Vec::new(),
        false_actions: Vec::new(),
    })
}

/// The engine a game without scripts saves: `ScriptEngine::reset` and
/// `newMap`'s.
fn engine_at_rest() -> ScriptEngine {
    ScriptEngine {
        end_game_timer: -1,
        first_update: true,
        objects_should_receive_difficulty_bonus: true,
        global_difficulty: 1,
        attack_infos: vec![AttackPriorityInfo {
            name: Vec::new(),
            default_priority: 1,
            priorities: HashMap::new(),
        }],
        ..ScriptEngine::default()
    }
}

/// The engine out of the list for the length of `f`, or one at rest
/// (dropped after) if the game runs no scripts.
fn with_engine<T>(
    list: &mut ObjectList,
    f: impl FnOnce(&mut ScriptEngine, &mut ObjectList) -> io::Result<T>,
) -> io::Result<T> {
    match list.scripts.take() {
        Some(mut engine) => {
            let result = f(&mut engine, list);
            list.scripts = Some(engine);
            result
        }
        None => f(&mut engine_at_rest(), list),
    }
}

fn xfer_count_u16(xfer: &mut dyn Xfer, len: usize) -> io::Result<usize> {
    let mut count = u16::try_from(len).map_err(|_| invalid("a list past 65535"))?;
    xfer.xfer_unsigned_short(&mut count)?;
    Ok(usize::from(count))
}

fn xfer_count_u32(xfer: &mut dyn Xfer, len: usize) -> io::Result<usize> {
    let mut count = u32::try_from(len).map_err(|_| invalid("a list too long"))?;
    xfer.xfer_unsigned_int(&mut count)?;
    Ok(count as usize)
}

fn xfer_string(xfer: &mut dyn Xfer, s: &[u8]) -> io::Result<Vec<u8>> {
    let mut s = s.to_vec();
    xfer.xfer_ascii_string(&mut s)?;
    Ok(s)
}

/// A team index as its `TeamID` through `xferUser`, `TEAM_ID_INVALID` for
/// none.
fn xfer_team(
    xfer: &mut dyn Xfer,
    team: &mut Option<usize>,
    ctx: &NewObjectContext<'_>,
) -> io::Result<()> {
    let id = team.map_or(TEAM_ID_INVALID, |t| ctx.teams.teams[t].id);
    let mut bytes = id.to_le_bytes();
    xfer.xfer_user(&mut bytes)?;
    if xfer.mode() == XferMode::Load {
        let id = u32::from_le_bytes(bytes);
        *team = if id == TEAM_ID_INVALID {
            None
        } else {
            Some(ctx.teams.find_team_by_id(id).ok_or_else(|| {
                invalid(format!(
                    "SequentialScript::xfer - Unable to find team by ID (#{id}) for m_teamToExecOn"
                ))
            })?)
        };
    }
    Ok(())
}

/// An object index as its ID, `INVALID_ID` for none. A load needs the
/// objects already loaded.
fn xfer_object(
    xfer: &mut dyn Xfer,
    object: &mut Option<usize>,
    list: &ObjectList,
) -> io::Result<()> {
    let mut id = object.map_or(INVALID_ID, |o| list.objects[o].id);
    xfer.xfer_object_id(&mut id)?;
    if xfer.mode() == XferMode::Load {
        *object = if id == INVALID_ID {
            None
        } else {
            Some(
                list.find(id)
                    .ok_or_else(|| invalid(format!("a script's object {id} is gone")))?,
            )
        };
    }
    Ok(())
}

/// `SequentialScript::xfer` version 1 (`ScriptEngine.cpp:8151`): the
/// team, the object, the script's name and where it is. A load leaves the
/// script by its name, returned.
fn xfer_sequential_script(
    xfer: &mut dyn Xfer,
    seq: &mut SequentialScript,
    ctx: &NewObjectContext<'_>,
) -> io::Result<Vec<u8>> {
    version(xfer, 1)?;
    xfer_team(xfer, &mut seq.team, ctx)?;
    xfer.xfer_object_id(&mut seq.object)?;
    let name = xfer_string(xfer, &seq.script.name)?;
    xfer.xfer_int(&mut seq.current_instruction)?;
    xfer.xfer_int(&mut seq.times_to_loop)?;
    xfer.xfer_int(&mut seq.frames_to_wait)?;
    xfer.xfer_bool(&mut seq.dont_advance_instruction)?;
    Ok(name)
}

fn empty_sequential_script() -> SequentialScript {
    SequentialScript {
        team: None,
        object: INVALID_ID,
        script: placeholder_script(),
        current_instruction: -1,
        times_to_loop: 0,
        frames_to_wait: -1,
        dont_advance_instruction: false,
        next: None,
    }
}

/// `AttackPriorityInfo::xfer` version 1 (`ScriptEngine.cpp:251`): the
/// name, the default, and each template's priority by its name (in
/// template order here; retail's hash map has its own).
fn xfer_attack_priority_info(
    xfer: &mut dyn Xfer,
    info: &mut AttackPriorityInfo,
    ctx: &NewObjectContext<'_>,
) -> io::Result<()> {
    version(xfer, 1)?;
    xfer.xfer_ascii_string(&mut info.name)?;
    xfer.xfer_int(&mut info.default_priority)?;
    let count = xfer_count_u16(xfer, info.priorities.len())?;
    if xfer.mode() == XferMode::Save {
        let mut entries: Vec<(usize, i32)> =
            info.priorities.iter().map(|(&t, &p)| (t, p)).collect();
        entries.sort_unstable();
        for (template, mut priority) in entries {
            xfer_string(xfer, &ctx.things.templates[template].name)?;
            xfer.xfer_int(&mut priority)?;
        }
    } else {
        info.priorities.clear();
        for _ in 0..count {
            let name = xfer_string(xfer, &[])?;
            let template = ctx.things.find_index(&name).ok_or_else(|| {
                invalid(format!(
                    "AttackPriorityInfo::xfer - Unable to find thing template '{}'",
                    String::from_utf8_lossy(&name)
                ))
            })?;
            let mut priority = 0;
            xfer.xfer_int(&mut priority)?;
            info.priorities.insert(template, priority);
        }
    }
    Ok(())
}

/// `xferListAsciiString` version 1 (`ScriptEngine.cpp:8534`) of a list
/// the port does not keep: saved empty, read past.
fn xfer_unkept_strings(xfer: &mut dyn Xfer) -> io::Result<()> {
    version(xfer, 1)?;
    let count = xfer_count_u16(xfer, 0)?;
    for _ in 0..count {
        xfer_string(xfer, &[])?;
    }
    Ok(())
}

/// `xferListAsciiStringUINT` version 1 (`ScriptEngine.cpp:8597`), in
/// list order.
fn xfer_strings_uint(xfer: &mut dyn Xfer, list: &mut Vec<(Vec<u8>, u32)>) -> io::Result<()> {
    version(xfer, 1)?;
    let count = xfer_count_u16(xfer, list.len())?;
    if xfer.mode() == XferMode::Save {
        for (name, frame) in list.iter() {
            xfer_string(xfer, name)?;
            xfer.xfer_unsigned_int(&mut frame.clone())?;
        }
    } else {
        list.clear();
        for _ in 0..count {
            let name = xfer_string(xfer, &[])?;
            let mut frame = 0;
            xfer.xfer_unsigned_int(&mut frame)?;
            list.push((name, frame));
        }
    }
    Ok(())
}

/// One player's `xferListAsciiStringObjectID` version 1
/// (`ScriptEngine.cpp:8672`) of a list the port keeps for every player
/// together; a load appends the player's entries.
fn xfer_player_names_ids(
    xfer: &mut dyn Xfer,
    all: &mut Vec<(usize, Vec<u8>, crate::object::ObjectId)>,
    player: usize,
) -> io::Result<()> {
    version(xfer, 1)?;
    let mine: Vec<_> = all.iter().filter(|e| e.0 == player).cloned().collect();
    let count = xfer_count_u16(xfer, mine.len())?;
    if xfer.mode() == XferMode::Save {
        for (_, name, mut id) in mine {
            xfer_string(xfer, &name)?;
            xfer.xfer_object_id(&mut id)?;
        }
    } else {
        for _ in 0..count {
            let name = xfer_string(xfer, &[])?;
            let mut id = INVALID_ID;
            xfer.xfer_object_id(&mut id)?;
            all.push((player, name, id));
        }
    }
    Ok(())
}

/// The `MAX_PLAYER_COUNT` lists of one kind, each player's in turn.
fn xfer_players_names_ids(
    xfer: &mut dyn Xfer,
    all: &mut Vec<(usize, Vec<u8>, crate::object::ObjectId)>,
    what: &str,
) -> io::Result<()> {
    let count = xfer_count_u16(xfer, MAX_PLAYER_COUNT)?;
    if count != MAX_PLAYER_COUNT {
        return Err(invalid(format!(
            "ScriptEngine::xfer - MAX_PLAYER_COUNT has changed, {what} size is now different"
        )));
    }
    if xfer.mode() == XferMode::Load {
        all.clear();
    }
    for player in 0..MAX_PLAYER_COUNT {
        xfer_player_names_ids(xfer, all, player)?;
    }
    Ok(())
}

/// `m_acquiredSciences`: `MAX_PLAYER_COUNT` of `Xfer::xferScienceVec`
/// version 1 (`Xfer.cpp:615`), each science by its internal name.
fn xfer_acquired_sciences(
    xfer: &mut dyn Xfer,
    all: &mut Vec<(usize, oxide_hour_data::science::ScienceType)>,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let count = xfer_count_u16(xfer, MAX_PLAYER_COUNT)?;
    if count != MAX_PLAYER_COUNT {
        return Err(invalid(
            "ScriptEngine::xfer - MAX_PLAYER_COUNT has changed, m_acquiredSciences size is now different",
        ));
    }
    if xfer.mode() == XferMode::Load {
        all.clear();
    }
    for player in 0..MAX_PLAYER_COUNT {
        version(xfer, 1)?;
        let mine: Vec<_> = all.iter().filter(|e| e.0 == player).map(|e| e.1).collect();
        let count = xfer_count_u16(xfer, mine.len())?;
        if xfer.mode() == XferMode::Save {
            for science in mine {
                xfer_string(xfer, &science_name(ctx, science))?;
            }
        } else {
            for _ in 0..count {
                let name = xfer_string(xfer, &[])?;
                all.push((player, science_named(ctx, &name)?));
            }
        }
    }
    Ok(())
}

/// `ScienceStore::getInternalNameForScience`.
fn science_name(
    ctx: &NewObjectContext<'_>,
    science: oxide_hour_data::science::ScienceType,
) -> Vec<u8> {
    ctx.name_keys
        .key_to_name(science)
        .map(<[u8]>::to_vec)
        .unwrap_or_default()
}

/// `ScienceStore::getScienceFromInternalName`, an unknown one an error.
fn science_named(
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
) -> io::Result<oxide_hour_data::science::ScienceType> {
    let key = ctx.name_keys.name_to_key(name);
    if ctx.sciences.find(key).is_none() {
        return Err(invalid(format!(
            "xferScienceType - Unknown science '{}'",
            String::from_utf8_lossy(name)
        )));
    }
    Ok(key)
}

/// `ScriptEngine::xfer` version 5 (`ScriptEngine.cpp:8836-9313`). A
/// load needs the objects loaded, and finds each sequential script's
/// script by its name as `SequentialScript::xfer` does.
pub fn xfer_script_engine(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let pending = with_engine(list, |engine, list| xfer_engine(xfer, engine, list, ctx))?;
    if xfer.mode() != XferMode::Load || list.scripts.is_none() {
        return Ok(());
    }
    let mut heads = Vec::with_capacity(pending.sequential.len());
    for (mut seq, name) in pending.sequential {
        seq.script = crate::script_engine::find_script_by_name(list, &name).ok_or_else(|| {
            invalid(
                "SequentialScript::xfer - m_scriptToExecuteSequentially is NULL but should not be",
            )
        })?;
        heads.push(seq);
    }
    list.scripts.as_mut().expect("checked").sequential_scripts = heads;
    Ok(())
}

fn xfer_engine(
    xfer: &mut dyn Xfer,
    e: &mut ScriptEngine,
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<ScriptEnginePending> {
    let saving = xfer.mode() == XferMode::Save;
    let v = version(xfer, SCRIPT_ENGINE_XFER_VERSION)?;
    let mut pending = ScriptEnginePending::default();

    // :8846 the sequential scripts, only those at the head of each chain.
    let count = xfer_count_u16(xfer, e.sequential_scripts.len())?;
    if saving {
        for seq in &mut e.sequential_scripts {
            xfer_sequential_script(xfer, seq, ctx)?;
        }
    } else {
        // Retail wants the list empty; a load in place replaces it.
        e.sequential_scripts.clear();
        for _ in 0..count {
            let mut seq = empty_sequential_script();
            let name = xfer_sequential_script(xfer, &mut seq, ctx)?;
            pending.sequential.push((seq, name));
        }
    }

    // :8896 the counters. Retail's slot 0 is `spare_counter`, used only
    // once the others are full; the port's counters are retail's from slot 1.
    let count = xfer_count_u16(xfer, e.counters.len() + 1)?;
    if count > MAX_COUNTERS {
        return Err(invalid(
            "ScriptEngine::xfer - MAX_COUNTERS has changed size, need to version this",
        ));
    }
    let mut counters = if saving {
        std::iter::once(e.spare_counter.clone())
            .chain(e.counters.iter().cloned())
            .collect()
    } else {
        vec![Counter::default(); count]
    };
    for c in &mut counters {
        xfer.xfer_int(&mut c.value)?;
        xfer.xfer_ascii_string(&mut c.name)?;
        xfer.xfer_bool(&mut c.is_countdown_timer)?;
    }
    let mut num = count as i32;
    xfer.xfer_int(&mut num)?;
    if !saving {
        let num = usize::try_from(num)
            .ok()
            .filter(|&n| (1..=MAX_COUNTERS).contains(&n))
            .ok_or_else(|| invalid(format!("m_numCounters {num}")))?;
        counters.resize(num, Counter::default());
        e.spare_counter = counters.remove(0);
        e.counter_at = counters
            .iter()
            .enumerate()
            .map(|(i, c)| (c.name.clone(), i))
            .collect();
        e.counters = counters;
    }

    // :8923 the flags, as the counters.
    let count = xfer_count_u16(xfer, e.flags.len() + 1)?;
    if count > MAX_FLAGS {
        return Err(invalid(
            "ScriptEngine::xfer - MAX_FLAGS has changed size, need to version this",
        ));
    }
    let mut flags: Vec<(Vec<u8>, bool)> = if saving {
        std::iter::once(e.spare_flag.clone())
            .chain(e.flags.iter().cloned())
            .collect()
    } else {
        vec![(Vec::new(), false); count]
    };
    for (name, value) in &mut flags {
        xfer.xfer_bool(value)?;
        xfer.xfer_ascii_string(name)?;
    }
    let mut num = count as i32;
    xfer.xfer_int(&mut num)?;
    if !saving {
        let num = usize::try_from(num)
            .ok()
            .filter(|&n| (1..=MAX_FLAGS).contains(&n))
            .ok_or_else(|| invalid(format!("m_numFlags {num}")))?;
        flags.resize(num, (Vec::new(), false));
        e.spare_flag = flags.remove(0);
        e.flag_at = flags
            .iter()
            .enumerate()
            .map(|(i, f)| (f.0.clone(), i))
            .collect();
        e.flags = flags;
    }

    // :8947 the attack priority sets, the default first.
    let count = xfer_count_u16(xfer, e.attack_infos.len())?;
    if count > MAX_ATTACK_PRIORITIES {
        return Err(invalid(
            "ScriptEngine::xfer - MAX_ATTACK_PRIORITIES size has changed, need to version this",
        ));
    }
    let empty_info = || AttackPriorityInfo {
        name: Vec::new(),
        default_priority: 1,
        priorities: HashMap::new(),
    };
    if !saving {
        e.attack_infos = (0..count).map(|_| empty_info()).collect();
    }
    for info in &mut e.attack_infos {
        xfer_attack_priority_info(xfer, info, ctx)?;
    }
    let mut num = count as i32;
    xfer.xfer_int(&mut num)?;
    if !saving {
        let num = usize::try_from(num)
            .ok()
            .filter(|&n| (1..=MAX_ATTACK_PRIORITIES).contains(&n))
            .ok_or_else(|| invalid(format!("m_numAttackInfo {num}")))?;
        e.attack_infos.resize_with(num, empty_info);
    }

    // :8968 the end game timer, and `m_closeWindowTimer`, which closes the
    // client's victory or defeat windows: not kept, saved as reset.
    xfer.xfer_int(&mut e.end_game_timer)?;
    xfer.xfer_int(&mut -1)?;

    // :8972 the named objects, by name here (retail's vector keeps the
    // order they were named in), each by its object's ID.
    let mut named: Vec<(Vec<u8>, Option<usize>)> = if saving {
        let mut named: Vec<_> = e.named.iter().map(|(n, &o)| (n.clone(), o)).collect();
        named.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        named
    } else {
        Vec::new()
    };
    let count = xfer_count_u16(xfer, named.len())?;
    if !saving {
        named = vec![(Vec::new(), None); count];
    }
    for (name, object) in &mut named {
        xfer.xfer_ascii_string(name)?;
        let mut id = object.map_or(INVALID_ID, |o| list.objects[o].id);
        xfer.xfer_object_id(&mut id)?;
        if !saving {
            *object = list.find(id);
            if object.is_none() && id != INVALID_ID {
                return Err(invalid(
                    "ScriptEngine::xfer - Unable to find object by ID for m_namedObjects",
                ));
            }
        }
    }
    if !saving {
        e.named = named.into_iter().collect();
    }

    // :9035 the first update.
    xfer.xfer_bool(&mut e.first_update)?;

    // :9038 the fade, the client's: saved finished, with `newMap`'s values.
    let mut fade = FADE_NONE.to_le_bytes();
    xfer.xfer_user(&mut fade)?;
    for mut real in [1.0f32, 0.0, 0.0] {
        // m_minFade, m_maxFade, m_curFadeValue
        xfer.xfer_real(&mut real)?;
    }
    for mut int in [0, 0, 0, FRAMES_TO_FADE_IN_AT_START] {
        // m_curFadeFrame, m_fadeFramesIncrease, m_fadeFramesHold,
        // m_fadeFramesDecrease
        xfer.xfer_int(&mut int)?;
    }

    // :9062 the completed videos, the client's, saved empty; the speech
    // and audio under test; the UI interactions, the client's.
    xfer_unkept_strings(xfer)?;
    xfer_strings_uint(xfer, &mut e.testing_speech)?;
    xfer_strings_uint(xfer, &mut e.testing_audio)?;
    xfer_unkept_strings(xfer)?;

    // :9074 the special powers triggered, midway and finished, and the
    // completed upgrades, each player's.
    xfer_players_names_ids(
        xfer,
        &mut e.triggered_special_powers,
        "m_triggeredSpecialPowers",
    )?;
    xfer_players_names_ids(xfer, &mut e.midway_special_powers, "m_midwaySpecialPowers")?;
    xfer_players_names_ids(
        xfer,
        &mut e.finished_special_powers,
        "m_finishedSpecialPowers",
    )?;
    xfer_players_names_ids(xfer, &mut e.completed_upgrades, "m_completedUpgrades")?;
    // :9126 the acquired sciences.
    xfer_acquired_sciences(xfer, &mut e.acquired_sciences, ctx)?;

    // :9139 the topple directions, `xferListAsciiStringCoord3D` version 1,
    // by name here.
    version(xfer, 1)?;
    let mut topples: Vec<(Vec<u8>, [f32; 3])> = e
        .topple_directions
        .iter()
        .map(|(n, &c)| (n.clone(), c))
        .collect();
    topples.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let count = xfer_count_u16(xfer, topples.len())?;
    if !saving {
        topples = vec![(Vec::new(), [0.0; 3]); count];
    }
    for (name, [x, y, z]) in &mut topples {
        xfer.xfer_ascii_string(name)?;
        let mut c = Coord3D {
            x: *x,
            y: *y,
            z: *z,
        };
        xfer.xfer_coord3d(&mut c)?;
        (*x, *y, *z) = (c.x, c.y, c.z);
    }
    if !saving {
        e.topple_directions = topples.into_iter().collect();
    }

    // :9142 the breeze, which only sways the client's trees: saved as
    // `ScriptEngine::reset` sets it (`ScriptEngine.cpp:5315-5322`).
    let direction = PI / 3.0;
    let lean = 0.07 * PI / 4.0;
    for mut real in [direction, direction.sin(), direction.cos(), lean, lean, 0.2] {
        // m_direction, m_directionVec, m_intensity, m_lean, m_randomness
        xfer.xfer_real(&mut real)?;
    }
    for mut short in [5 * 30, 0] {
        // m_breezePeriod, m_breezeVersion
        xfer.xfer_short(&mut short)?;
    }

    // :9152 the game's difficulty, a four-byte enum.
    let mut difficulty = e.global_difficulty.to_le_bytes();
    xfer.xfer_user(&mut difficulty)?;
    e.global_difficulty = i32::from_le_bytes(difficulty);
    // :9155 frozen by a script.
    xfer.xfer_bool(&mut e.freeze_by_script)?;

    if v >= 2 {
        // :9162 the named reveals.
        let count = xfer_count_u16(xfer, e.named_reveals.len())?;
        if !saving {
            e.named_reveals = (0..count)
                .map(|_| NamedReveal {
                    name: Vec::new(),
                    waypoint: Vec::new(),
                    radius: 0.0,
                    player: Vec::new(),
                })
                .collect();
        }
        for reveal in &mut e.named_reveals {
            xfer.xfer_ascii_string(&mut reveal.name)?;
            xfer.xfer_ascii_string(&mut reveal.waypoint)?;
            xfer.xfer_real(&mut reveal.radius)?;
            xfer.xfer_ascii_string(&mut reveal.player)?;
        }
        // :9226 the object type lists, each `ObjectTypes::xfer` version 1
        // (`ObjectTypes.cpp:145`), by name here.
        let mut lists: Vec<(Vec<u8>, Vec<Vec<u8>>)> = e
            .object_type_lists
            .iter()
            .map(|(n, t)| (n.clone(), t.clone()))
            .collect();
        lists.sort_unstable_by(|a, b| a.0.cmp(&b.0));
        let count = xfer_count_u16(xfer, lists.len())?;
        if !saving {
            lists = vec![(Vec::new(), Vec::new()); count];
        }
        for (name, types) in &mut lists {
            version(xfer, 1)?;
            xfer.xfer_ascii_string(name)?;
            let count = xfer_count_u16(xfer, types.len())?;
            if !saving {
                *types = vec![Vec::new(); count];
            }
            for t in types.iter_mut() {
                xfer.xfer_ascii_string(t)?;
            }
        }
        if !saving {
            e.object_type_lists = lists.into_iter().collect();
        }
    }
    if v >= 3 {
        xfer.xfer_bool(&mut e.objects_should_receive_difficulty_bonus)?;
    } else {
        e.objects_should_receive_difficulty_bonus = true;
    }
    if v >= 4 {
        // `m_currentTrackName`: the music is the client's.
        xfer_string(xfer, &[])?;
    }
    if v >= 5 {
        xfer.xfer_bool(&mut e.choose_victim_always_uses_normal)?;
    } else {
        e.choose_victim_always_uses_normal = false;
    }
    // A load with no fade running starts one in from black: the client's.
    Ok(pending)
}

/// `ScriptEngine::loadPostProcess` (`ScriptEngine.cpp:9318`), once every
/// block has loaded: every object takes the difficulty bonus flag, as
/// `doEnableOrDisableObjectDifficultyBonuses` (`ScriptActions.cpp:6363`)
/// gives it, which the port's `OBJECT_ALLOW_BONUSES` does over the whole
/// list. The music track it restarts is the client's.
pub fn script_engine_load_post_process(list: &mut ObjectList) {
    let Some(engine) = &list.scripts else {
        return;
    };
    let bonus = engine.objects_should_receive_difficulty_bonus;
    for object in &mut list.objects {
        object.is_receiving_difficulty_bonus = bonus;
    }
}

/// `Script::xfer` version 1 (`Scripts.cpp:975`): whether it is active.
fn xfer_script(xfer: &mut dyn Xfer, script: Option<&mut RunningScript>) -> io::Result<()> {
    version(xfer, 1)?;
    match script {
        Some(s) => xfer.xfer_bool(&mut s.active),
        // Retail's recovery script for a list that has shrunk.
        None => xfer.xfer_bool(&mut false),
    }
}

/// A list of scripts as `ScriptList::xfer` and `ScriptGroup::xfer` walk
/// it: the count, then each. A load whose count is not the list's does as
/// retail's recovery: extra scripts read into a spare, missing ones left.
fn xfer_scripts(xfer: &mut dyn Xfer, scripts: &mut [RunningScript]) -> io::Result<()> {
    let count = xfer_count_u16(xfer, scripts.len())?;
    for i in 0..count {
        xfer_script(xfer, scripts.get_mut(i))?;
    }
    Ok(())
}

/// `SidesList::xfer` version 1 (`SidesList.cpp:854`): the side count,
/// then each side's script list if it has one, `ScriptList::xfer`
/// version 1 (`Scripts.cpp:249`): its scripts, then its groups, each
/// `ScriptGroup::xfer` version 2 (`Scripts.cpp:693`), the group's active
/// flag and its scripts.
pub fn xfer_sides_list(xfer: &mut dyn Xfer, list: &mut ObjectList) -> io::Result<()> {
    let mut empty = Vec::new();
    let sides = match list.scripts.as_mut() {
        Some(e) => &mut e.sides,
        None => &mut empty,
    };
    version(xfer, 1)?;
    let mut count = i32::try_from(sides.len()).map_err(|_| invalid("too many sides"))?;
    xfer.xfer_int(&mut count)?;
    if count as usize != sides.len() {
        return Err(invalid(
            "SidesList::xfer - The sides list size has changed, this was not supposed to happen",
        ));
    }
    for side in sides.iter_mut() {
        let mut present = side.has_list;
        xfer.xfer_bool(&mut present)?;
        if present != side.has_list {
            return Err(invalid(
                "SidesList::xfer - script list missing/present mismatch",
            ));
        }
        if !present {
            continue;
        }
        version(xfer, 1)?;
        xfer_scripts(xfer, &mut side.scripts)?;
        let count = xfer_count_u16(xfer, side.groups.len())?;
        for i in 0..count {
            let mut spare = false;
            let group = side.groups.get_mut(i);
            let group_version = version(xfer, 2)?;
            match group {
                Some(g) => {
                    if group_version >= 2 {
                        xfer.xfer_bool(&mut g.active)?;
                    }
                    xfer_scripts(xfer, &mut g.scripts)?;
                }
                None => {
                    if group_version >= 2 {
                        xfer.xfer_bool(&mut spare)?;
                    }
                    xfer_scripts(xfer, &mut [])?;
                }
            }
        }
    }
    Ok(())
}

/// Every condition's and parameter's address in a walk of the sides'
/// scripts: each side's scripts, then its groups' scripts; in each, every
/// condition then its parameters, then the actions' and the false
/// actions' parameters. The caches keyed by an address go by its place
/// here.
pub fn script_addresses(engine: &ScriptEngine) -> Vec<usize> {
    let mut addresses = Vec::new();
    for side in &engine.sides {
        let groups = side.groups.iter().flat_map(|g| &g.scripts);
        for running in side.scripts.iter().chain(groups) {
            let script = &*running.script;
            for c in script.or_conditions.iter().flatten() {
                addresses.push(std::ptr::from_ref(c) as usize);
                addresses.extend(c.parameters.iter().map(|p| std::ptr::from_ref(p) as usize));
            }
            for a in script.actions.iter().chain(&script.false_actions) {
                addresses.extend(a.parameters.iter().map(|p| std::ptr::from_ref(p) as usize));
            }
        }
    }
    addresses
}

/// A cache keyed by address, by place: the count, then each entry's place
/// and value, in place order.
fn xfer_address_cache<V: Clone>(
    xfer: &mut dyn Xfer,
    cache: &mut HashMap<usize, V>,
    addresses: &[usize],
    what: &str,
    mut value: impl FnMut(&mut dyn Xfer, &mut V) -> io::Result<()>,
    empty: V,
) -> io::Result<()> {
    if xfer.mode() == XferMode::Save {
        let places: HashMap<usize, usize> =
            addresses.iter().enumerate().map(|(i, &a)| (a, i)).collect();
        let mut entries = Vec::with_capacity(cache.len());
        for (address, v) in cache.iter() {
            let place = places
                .get(address)
                .ok_or_else(|| invalid(format!("a {what} not of the sides' scripts")))?;
            entries.push((*place, v.clone()));
        }
        entries.sort_unstable_by_key(|e| e.0);
        xfer_count_u32(xfer, entries.len())?;
        for (place, mut v) in entries {
            let mut place = place as u32;
            xfer.xfer_unsigned_int(&mut place)?;
            value(xfer, &mut v)?;
        }
    } else {
        let count = xfer_count_u32(xfer, 0)?;
        cache.clear();
        for _ in 0..count {
            let mut place = 0u32;
            xfer.xfer_unsigned_int(&mut place)?;
            let address = *addresses
                .get(place as usize)
                .ok_or_else(|| invalid(format!("a {what} past the sides' scripts")))?;
            let mut v = empty.clone();
            value(xfer, &mut v)?;
            cache.insert(address, v);
        }
    }
    Ok(())
}

/// An optional index as an `i32`, -1 for none.
fn xfer_index(xfer: &mut dyn Xfer, index: &mut Option<usize>) -> io::Result<()> {
    let mut i = index.map_or(-1, |i| i as i32);
    xfer.xfer_int(&mut i)?;
    *index = usize::try_from(i).ok();
    Ok(())
}

/// A sequential script and those to follow it, whole.
fn xfer_sequential_chain(
    xfer: &mut dyn Xfer,
    seq: &mut SequentialScript,
    ctx: &NewObjectContext<'_>,
    names: &mut Vec<Vec<u8>>,
) -> io::Result<()> {
    names.push(xfer_sequential_script(xfer, seq, ctx)?);
    let mut has_next = seq.next.is_some();
    xfer.xfer_bool(&mut has_next)?;
    if has_next {
        let next = seq
            .next
            .get_or_insert_with(|| Box::new(empty_sequential_script()));
        xfer_sequential_chain(xfer, next, ctx, names)?;
    } else {
        seq.next = None;
    }
    Ok(())
}

/// Each script of a chain found by its name, in the chain's order.
fn find_chain_scripts(
    seq: &mut SequentialScript,
    found: &mut impl Iterator<Item = Rc<Script>>,
) -> io::Result<()> {
    seq.script = found
        .next()
        .ok_or_else(|| invalid("a sequential script without its script"))?;
    match &mut seq.next {
        Some(next) => find_chain_scripts(next, found),
        None => Ok(()),
    }
}

/// What the port keeps of the scripts that retail's layouts do not carry,
/// version 1, as `CHUNK_IronDunesScripts`:
/// - each script's `m_frameToEvaluate` and condition team name;
/// - the player each side runs as, and the challenge flag;
/// - the current player, the condition and calling teams and objects;
/// - the campaign's victory, once a script ends the game;
/// - every sequential script with those to follow it;
/// - the special power, upgrade and science lists in their order across
///   players;
/// - the object counts (`m_objectCounts`) and the frame they last changed
///   (`m_frameObjectCountChanged`, on the list);
/// - the transport statuses (`s_transportStatuses`);
/// - the conditions' caches and the parameters' players and frames;
/// - which team prototypes have their generic scripts found.
///
/// The build facilities the conditions look up once are the templates',
/// and the client's hooks (its actions, view and logical audio) are not
/// the logic's; neither is saved.
pub fn xfer_script_extras(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    version(xfer, 1)?;
    let mut has_engine = list.scripts.is_some();
    xfer.xfer_bool(&mut has_engine)?;
    if has_engine != list.scripts.is_some() {
        return Err(invalid(
            "the scripts' extras are for a game with other scripts",
        ));
    }
    xfer.xfer_unsigned_int(&mut list.frame_object_count_changed)?;
    xfer_generic_scripts(xfer, list, ctx)?;
    if !has_engine {
        return Ok(());
    }
    let names = with_engine(list, |e, list| xfer_engine_extras(xfer, e, list, ctx))?;
    if xfer.mode() == XferMode::Load {
        let mut found = Vec::with_capacity(names.len());
        for name in names {
            found.push(
                crate::script_engine::find_script_by_name(list, &name).ok_or_else(|| {
                    invalid(format!(
                        "no script {} for a sequential script",
                        String::from_utf8_lossy(&name)
                    ))
                })?,
            );
        }
        let mut found = found.into_iter();
        let engine = list.scripts.as_mut().expect("checked");
        for seq in &mut engine.sequential_scripts {
            find_chain_scripts(seq, &mut found)?;
        }
    }
    Ok(())
}

/// `TeamPrototype::m_genericScriptsToRun`: the prototypes whose scripts
/// are found, each slot's found flag; a load finds them again by name.
fn xfer_generic_scripts(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
) -> io::Result<()> {
    let protos: Vec<usize> = list.team_generic_scripts.keys().copied().collect();
    let count = xfer_count_u32(xfer, protos.len())?;
    let protos = if xfer.mode() == XferMode::Save {
        protos
    } else {
        list.team_generic_scripts.clear();
        vec![0; count]
    };
    for mut proto in protos {
        let mut index = proto as u32;
        xfer.xfer_unsigned_int(&mut index)?;
        proto = index as usize;
        let template = &ctx
            .teams
            .prototypes
            .get(proto)
            .ok_or_else(|| invalid("a generic script's team prototype is gone"))?
            .template;
        let names = template.team_generic_scripts.clone();
        let mut scripts: [Option<Rc<Script>>; crate::team::MAX_GENERIC_SCRIPTS] =
            match list.team_generic_scripts.get(&proto) {
                Some(s) => s.clone(),
                None => std::array::from_fn(|_| None),
            };
        for (slot, script) in scripts.iter_mut().enumerate() {
            let mut found = script.is_some();
            xfer.xfer_bool(&mut found)?;
            if xfer.mode() == XferMode::Load {
                *script = if found {
                    Some(
                        crate::script_engine::find_script_by_name(list, &names[slot])
                            .ok_or_else(|| invalid("a team's generic script is gone"))?,
                    )
                } else {
                    None
                };
            }
        }
        if xfer.mode() == XferMode::Load {
            list.team_generic_scripts.insert(proto, scripts);
        }
    }
    Ok(())
}

fn xfer_running(xfer: &mut dyn Xfer, script: &mut RunningScript) -> io::Result<()> {
    xfer.xfer_unsigned_int(&mut script.frame_to_evaluate)?;
    xfer.xfer_ascii_string(&mut script.condition_team_name)
}

/// The engine's part of the extras; a load returns the sequential
/// scripts' names, in chain order, to find.
fn xfer_engine_extras(
    xfer: &mut dyn Xfer,
    e: &mut ScriptEngine,
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<Vec<Vec<u8>>> {
    let saving = xfer.mode() == XferMode::Save;
    let count = xfer_count_u32(xfer, e.sides.len())?;
    if count != e.sides.len() {
        return Err(invalid("the scripts' extras' sides are not the engine's"));
    }
    for side in &mut e.sides {
        let count = xfer_count_u32(xfer, side.scripts.len())?;
        let groups = xfer_count_u32(xfer, side.groups.len())?;
        if count != side.scripts.len() || groups != side.groups.len() {
            return Err(invalid("the scripts' extras' scripts are not the side's"));
        }
        for script in &mut side.scripts {
            xfer_running(xfer, script)?;
        }
        for group in &mut side.groups {
            let count = xfer_count_u32(xfer, group.scripts.len())?;
            if count != group.scripts.len() {
                return Err(invalid("the scripts' extras' scripts are not the group's"));
            }
            for script in &mut group.scripts {
                xfer_running(xfer, script)?;
            }
        }
    }

    let count = xfer_count_u32(xfer, e.side_players.len())?;
    if !saving {
        e.side_players = vec![None; count];
    }
    for player in &mut e.side_players {
        xfer_index(xfer, player)?;
    }
    xfer.xfer_bool(&mut e.challenge)?;
    xfer_index(xfer, &mut e.current_player)?;
    xfer_team(xfer, &mut e.condition_team, ctx)?;
    xfer_team(xfer, &mut e.calling_team, ctx)?;
    xfer_object(xfer, &mut e.calling_object, list)?;
    xfer_object(xfer, &mut e.condition_object, list)?;
    let mut victorious = match e.victorious {
        None => 0u8,
        Some(false) => 1,
        Some(true) => 2,
    };
    xfer.xfer_unsigned_byte(&mut victorious)?;
    e.victorious = match victorious {
        0 => None,
        1 => Some(false),
        2 => Some(true),
        v => return Err(invalid(format!("victorious {v}"))),
    };

    let count = xfer_count_u32(xfer, e.sequential_scripts.len())?;
    if !saving {
        e.sequential_scripts = (0..count).map(|_| empty_sequential_script()).collect();
    }
    let mut names = Vec::new();
    for seq in &mut e.sequential_scripts {
        xfer_sequential_chain(xfer, seq, ctx, &mut names)?;
    }

    for all in [
        &mut e.triggered_special_powers,
        &mut e.midway_special_powers,
        &mut e.finished_special_powers,
        &mut e.completed_upgrades,
    ] {
        let count = xfer_count_u32(xfer, all.len())?;
        if !saving {
            *all = vec![(0, Vec::new(), INVALID_ID); count];
        }
        for (player, name, id) in all.iter_mut() {
            let mut p = *player as u32;
            xfer.xfer_unsigned_int(&mut p)?;
            *player = p as usize;
            xfer.xfer_ascii_string(name)?;
            xfer.xfer_object_id(id)?;
        }
    }
    let count = xfer_count_u32(xfer, e.acquired_sciences.len())?;
    if saving {
        for &(player, science) in &e.acquired_sciences {
            xfer.xfer_unsigned_int(&mut (player as u32))?;
            xfer_string(xfer, &science_name(ctx, science))?;
        }
    } else {
        e.acquired_sciences.clear();
        for _ in 0..count {
            let mut player = 0u32;
            xfer.xfer_unsigned_int(&mut player)?;
            let name = xfer_string(xfer, &[])?;
            e.acquired_sciences
                .push((player as usize, science_named(ctx, &name)?));
        }
    }

    let mut counts: Vec<((usize, Vec<u8>), i32)> = e
        .object_counts
        .iter()
        .map(|(k, &v)| (k.clone(), v))
        .collect();
    counts.sort_unstable_by(|a, b| a.0.cmp(&b.0));
    let count = xfer_count_u32(xfer, counts.len())?;
    if !saving {
        counts = vec![((0, Vec::new()), 0); count];
    }
    for ((player, name), value) in &mut counts {
        let mut p = *player as u32;
        xfer.xfer_unsigned_int(&mut p)?;
        *player = p as usize;
        xfer.xfer_ascii_string(name)?;
        xfer.xfer_int(value)?;
    }
    if !saving {
        e.object_counts = counts.into_iter().collect();
    }

    let mut statuses: Vec<(u32, (u32, usize))> =
        e.transport_statuses.iter().map(|(&k, &v)| (k, v)).collect();
    statuses.sort_unstable();
    let count = xfer_count_u32(xfer, statuses.len())?;
    if !saving {
        statuses = vec![(0, (0, 0)); count];
    }
    for (id, (frame, riders)) in &mut statuses {
        xfer.xfer_object_id(id)?;
        xfer.xfer_unsigned_int(frame)?;
        let mut r = *riders as u32;
        xfer.xfer_unsigned_int(&mut r)?;
        *riders = r as usize;
    }
    if !saving {
        e.transport_statuses = statuses.into_iter().collect();
    }

    let addresses = script_addresses(e);
    xfer_address_cache(
        xfer,
        &mut e.condition_caches,
        &addresses,
        "condition cache",
        |x, c: &mut ConditionCache| {
            x.xfer_int(&mut c.data)?;
            x.xfer_unsigned_int(&mut c.frame)
        },
        ConditionCache::default(),
    )?;
    xfer_address_cache(
        xfer,
        &mut e.player_params,
        &addresses,
        "player parameter",
        |x, p: &mut Option<usize>| xfer_index(x, p),
        None,
    )?;
    xfer_address_cache(
        xfer,
        &mut e.power_ready_frames,
        &addresses,
        "special power parameter",
        |x, f: &mut i32| x.xfer_int(f),
        0,
    )?;
    Ok(names)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::script_engine::{RunningGroup, SideScripts};
    use oxide_hour_core::xfer::{XferLoad, XferSave};
    use oxide_hour_map::script::{Condition, Parameter, ScriptAction};
    use std::io::Cursor;

    fn parameter(s: &[u8]) -> Parameter {
        Parameter {
            parameter_type: 0,
            initialized: true,
            int: 3,
            real: 0.0,
            string: s.to_vec(),
            coord: [0.0; 3],
            object_status: 0,
        }
    }

    fn script(name: &[u8]) -> Script {
        Script {
            name: name.to_vec(),
            is_active: true,
            or_conditions: vec![vec![Condition {
                condition_type: 0,
                parameters: vec![parameter(b"a"), parameter(b"b")],
            }]],
            actions: vec![ScriptAction {
                action_type: 0,
                parameters: vec![parameter(b"c")],
            }],
            ..(*placeholder_script()).clone()
        }
    }

    fn running(name: &[u8], active: bool, frame: u32) -> RunningScript {
        RunningScript {
            script: Rc::new(script(name)),
            active,
            frame_to_evaluate: frame,
            condition_team_name: name.to_vec(),
        }
    }

    /// An engine with something in every part the snapshot carries that
    /// needs no game.
    fn busy_engine() -> ScriptEngine {
        let mut e = engine_at_rest();
        e.sides = vec![
            SideScripts {
                has_list: true,
                scripts: vec![running(b"One", true, 40), running(b"Two", false, 7)],
                groups: vec![RunningGroup {
                    name: b"G".to_vec(),
                    active: false,
                    is_subroutine: false,
                    scripts: vec![running(b"Three", false, 9)],
                }],
            },
            SideScripts::default(),
        ];
        for (i, name) in [b"c1".as_slice(), b"c2"].into_iter().enumerate() {
            e.counters.push(Counter {
                name: name.to_vec(),
                value: 10 - i as i32,
                is_countdown_timer: i == 1,
            });
            e.counter_at.insert(name.to_vec(), i);
        }
        e.flags.push((b"f".to_vec(), true));
        e.flag_at.insert(b"f".to_vec(), 0);
        // Retail's slot 0, in use once the others are full.
        e.spare_counter = Counter {
            name: Vec::new(),
            value: 3,
            is_countdown_timer: true,
        };
        e.spare_flag = (Vec::new(), true);
        e.attack_infos.push(AttackPriorityInfo {
            name: b"set".to_vec(),
            default_priority: 4,
            priorities: HashMap::new(),
        });
        e.end_game_timer = 55;
        e.first_update = false;
        e.named.insert(b"gone".to_vec(), None);
        e.triggered_special_powers = vec![(3, b"p".to_vec(), 8), (1, b"q".to_vec(), 9)];
        e.completed_upgrades = vec![(2, b"u".to_vec(), 4)];
        e.testing_speech = vec![(b"Taunt".to_vec(), 232), (b"Older".to_vec(), 40)];
        e.testing_audio = vec![(b"Snipe".to_vec(), 36)];
        e.topple_directions
            .insert(b"tree".to_vec(), [1.0, -2.0, 0.5]);
        e.global_difficulty = 2;
        e.freeze_by_script = true;
        e.named_reveals.push(NamedReveal {
            name: b"r".to_vec(),
            waypoint: b"w".to_vec(),
            radius: 12.5,
            player: b"pl".to_vec(),
        });
        e.object_type_lists
            .insert(b"list".to_vec(), vec![b"A".to_vec(), b"B".to_vec()]);
        e.objects_should_receive_difficulty_bonus = false;
        e.choose_victim_always_uses_normal = true;
        e.side_players = vec![Some(2), None];
        e.challenge = true;
        e.current_player = Some(1);
        e.victorious = Some(true);
        e.object_counts.insert((1, b"list".to_vec()), 6);
        e.transport_statuses.insert(12, (30, 2));
        let addresses = script_addresses(&e);
        e.condition_caches.insert(
            addresses[0],
            ConditionCache {
                data: -1,
                frame: 77,
            },
        );
        e.player_params.insert(addresses[1], Some(4));
        e.power_ready_frames.insert(addresses[3], 300);
        e
    }

    fn with_ctx<T>(f: impl FnOnce(&mut NewObjectContext<'_>) -> T) -> T {
        use crate::body::BodyGlobals;
        use crate::minefield::MinefieldGlobals;
        let mut data = oxide_hour_data::GameData::default();
        data.init_upgrade_center();
        let mut name_keys = std::mem::take(&mut data.name_keys);
        let mut players = crate::player::PlayerList::new(&mut name_keys);
        let mut teams = crate::team::TeamFactory::default();
        let mut random = oxide_hour_core::random::Random::new(1);
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut name_keys,
            random: &mut random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 0,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: data.active_ai_data(),
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: None,
            art: None,
        };
        f(&mut ctx)
    }

    #[test]
    fn the_sides_list_carries_the_active_flags_in_retails_layout() {
        let mut list = ObjectList::default();
        list.scripts = Some(Box::new(busy_engine()));
        let mut xfer = XferSave::new(Cursor::new(Vec::new()));
        xfer_sides_list(&mut xfer, &mut list).unwrap();
        let bytes = xfer.into_inner().into_inner();
        // Version, two sides; the first's list: version, two scripts
        // (version, active), one group (version, active, one script).
        assert_eq!(
            bytes,
            [1, 2, 0, 0, 0, 1, 1, 2, 0, 1, 1, 1, 0, 1, 0, 2, 0, 1, 0, 1, 0, 0]
        );
        let mut loaded = ObjectList::default();
        let mut engine = list.scripts.clone().unwrap();
        engine.sides[0].scripts[0].active = false;
        engine.sides[0].scripts[1].active = true;
        engine.sides[0].groups[0].active = true;
        loaded.scripts = Some(engine);
        xfer_sides_list(&mut XferLoad::new(Cursor::new(&bytes[..])), &mut loaded).unwrap();
        assert_eq!(loaded.scripts, list.scripts);
    }

    #[test]
    fn the_engine_round_trips_its_state() {
        with_ctx(|ctx| {
            let mut list = ObjectList::default();
            let mut engine = busy_engine();
            let two = Rc::clone(&engine.sides[0].scripts[1].script);
            let three = Rc::clone(&engine.sides[0].groups[0].scripts[0].script);
            let mut head = empty_sequential_script();
            head.object = 5;
            head.script = Rc::clone(&two);
            head.current_instruction = 1;
            head.times_to_loop = -1;
            head.frames_to_wait = 12;
            head.dont_advance_instruction = true;
            let mut next = empty_sequential_script();
            next.object = 5;
            next.script = three;
            head.next = Some(Box::new(next));
            engine.sequential_scripts.push(head);
            list.scripts = Some(Box::new(engine));
            list.frame_object_count_changed = 31;
            let mut xfer = XferSave::new(Cursor::new(Vec::new()));
            xfer_script_engine(&mut xfer, &mut list, ctx).unwrap();
            let retail_len = xfer.into_inner().into_inner().len();
            let mut xfer = XferSave::new(Cursor::new(Vec::new()));
            xfer_script_engine(&mut xfer, &mut list, ctx).unwrap();
            xfer_script_extras(&mut xfer, &mut list, ctx).unwrap();
            let bytes = xfer.into_inner().into_inner();

            let before = list.clone();
            let mut rest = engine_at_rest();
            rest.sides = before.scripts.as_ref().unwrap().sides.clone();
            for side in &mut rest.sides {
                for s in &mut side.scripts {
                    s.frame_to_evaluate = 0;
                    s.condition_team_name.clear();
                }
            }
            list.scripts = Some(Box::new(rest));
            list.frame_object_count_changed = 0;

            // Retail's layout alone keeps only the chain's head.
            let mut xfer = XferLoad::new(Cursor::new(&bytes[..retail_len]));
            xfer_script_engine(&mut xfer, &mut list, ctx).unwrap();
            let heads = &list.scripts.as_ref().unwrap().sequential_scripts;
            assert_eq!(heads.len(), 1);
            assert!(Rc::ptr_eq(&heads[0].script, &two));
            assert!(heads[0].next.is_none());
            assert_eq!(heads[0].frames_to_wait, 12);

            let mut xfer = XferLoad::new(Cursor::new(&bytes[..]));
            xfer_script_engine(&mut xfer, &mut list, ctx).unwrap();
            xfer_script_extras(&mut xfer, &mut list, ctx).unwrap();
            script_engine_load_post_process(&mut list);
            assert_eq!(list.scripts, before.scripts);
            assert_eq!(list.frame_object_count_changed, 31);
            let (a, b) = (list.scripts.unwrap(), before.scripts.unwrap());
            assert_eq!(a.named, b.named);
            assert_eq!(a.counter_at, b.counter_at);
            assert_eq!(a.flag_at, b.flag_at);
            assert_eq!(a.condition_caches, b.condition_caches);
            assert_eq!(a.player_params, b.player_params);
            assert_eq!(a.power_ready_frames, b.power_ready_frames);
        });
    }

    #[test]
    fn a_cache_off_the_sides_scripts_is_refused() {
        with_ctx(|ctx| {
            let mut list = ObjectList::default();
            let mut engine = busy_engine();
            engine.player_params.insert(1, None);
            list.scripts = Some(Box::new(engine));
            let mut xfer = XferSave::new(Cursor::new(Vec::new()));
            assert!(xfer_script_extras(&mut xfer, &mut list, ctx).is_err());
        });
    }
}
