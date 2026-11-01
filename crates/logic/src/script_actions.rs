// Based on EA's ScriptActions.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ScriptActions`: what scripts do to the game. The camera, sound, radar
//! events, captions and the rest of the client's are not part of the game's
//! logic.

use crate::body::{attempt_damage, DamageInfo};
use crate::death::kill;
use crate::destroy::destroy_object;
use crate::object::{new_object, set_position, NewObjectContext, ObjectList};
use crate::partition::SightingInfo;
use crate::player::{PlayerType, Relationship};
use crate::script_engine::{engine, player_named, team_named, unit_named};
use iron_dunes_map::script::ScriptAction;
use iron_dunes_map::script_templates::{action, ACTION_TEMPLATES};
use std::io;

/// `DISABLED_HELD`.
const DISABLED_HELD: usize = 3;
const LOGICFRAMES_PER_SECOND: f32 = 30.0;

/// `AttackPriorityInfo`'s default and the relation a script gives as a number.
fn relation(value: i32) -> Relationship {
    match value {
        0 => Relationship::Enemies,
        1 => Relationship::Neutral,
        _ => Relationship::Allies,
    }
}

fn waypoint_location(ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<[f32; 3]> {
    let terrain = ctx.terrain?;
    terrain
        .waypoints
        .iter()
        .find(|waypoint| waypoint.name == name)
        .map(|waypoint| waypoint.location)
}

/// The player by name if there is one, else every human player.
fn player_or_humans(list: &ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> Vec<usize> {
    if !name.is_empty() {
        if let Some(player) = player_named(list, ctx, name) {
            return vec![player];
        }
    }
    (0..ctx.players.player_count)
        .filter(|&i| ctx.players.players[i].player_type == PlayerType::Human)
        .collect()
}

/// `getHumanPlayerMask` where no player is named. The retail form starts
/// from an uninitialized mask; this is what it means to do.
fn player_mask_or_humans(list: &ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> u16 {
    player_or_humans(list, ctx, name)
        .into_iter()
        .fold(0, |mask, player| mask | 1 << player)
}

/// `doRevealMapAtWaypoint` and `doShroudMapAtWaypoint`: done and undone.
fn pulse_at_waypoint(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    a: &ScriptAction,
    reveal: bool,
) {
    let Some(location) = waypoint_location(ctx, &a.parameters[0].string) else {
        return;
    };
    let mask = player_mask_or_humans(list, ctx, &a.parameters[2].string);
    let sighting = SightingInfo {
        location,
        how_far: a.parameters[1].real,
        for_whom: mask,
        data: 0,
    };
    let count = ctx.players.player_count;
    if reveal {
        list.partition.shroud_reveal(&sighting, count, true);
        list.partition.shroud_reveal(&sighting, count, false);
    } else {
        list.partition.shroud_cover(&sighting, count, true);
        list.partition.shroud_cover(&sighting, count, false);
    }
}

/// `doNamedMapReveal` and `undoNamedMapReveal`: for its player only.
fn named_reveal(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], add: bool) {
    let Some(reveal) = engine(list)
        .named_reveals
        .iter()
        .find(|reveal| reveal.name == name)
        .cloned()
    else {
        return;
    };
    let Some(location) = waypoint_location(ctx, &reveal.waypoint) else {
        return;
    };
    let Some(player) = player_named(list, ctx, &reveal.player) else {
        return;
    };
    let sighting = SightingInfo {
        location,
        how_far: reveal.radius,
        for_whom: 1 << player,
        data: 0,
    };
    list.partition
        .shroud_reveal(&sighting, ctx.players.player_count, add);
}

/// `doSetMoney` and `doGiveMoney`'s `Money::deposit`, without the sound.
fn deposit(ctx: &mut NewObjectContext<'_>, player: usize, amount: u32) {
    let p = &mut ctx.players.players[player];
    p.money = p.money.wrapping_add(amount);
    p.money_earned = p.money_earned.wrapping_add(amount as i32);
}

/// `damageTeamMembers` and `doNamedDamage`'s damage.
fn unresistable(amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: iron_dunes_data::armor::DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "UNRESISTABLE")
            .expect("the unresistable damage type"),
        death_type: iron_dunes_data::armor::DEATH_NAMES
            .iter()
            .position(|&name| name == "NORMAL")
            .expect("the normal death"),
        source: None,
        amount,
        kill: false,
    }
}

/// `Team::deleteTeam`. A default team's containers empty first, so the
/// members' teams do not change under this.
fn delete_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    ignore_dead: bool,
) -> io::Result<()> {
    let proto = ctx.teams.teams[team].prototype;
    let owner = ctx.teams.prototypes[proto].owner;
    if ctx.players.players[owner].default_team == Some(team) {
        crate::contain::evacuate_all(list, ctx, &ctx.teams.teams[team].members.clone())?;
    }
    for member in ctx.teams.teams[team].members.clone() {
        if !(ignore_dead && list.objects[member].effectively_dead) {
            destroy_object(list, ctx, member)?;
        }
    }
    Ok(())
}

/// `Team::killTeam`: containers empty, then the members die but for those
/// dead already, and beacons (which die by being destroyed). Tech
/// buildings go neutral, which changing a team does not yet do.
fn kill_team(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> io::Result<()> {
    let members = ctx.teams.teams[team].members.clone();
    crate::contain::evacuate_all(list, ctx, &members)?;
    for member in ctx.teams.teams[team].members.clone() {
        let o = &list.objects[member];
        if o.status & crate::object::OBJECT_STATUS_DESTROYED != 0 || o.effectively_dead {
            continue;
        }
        let thing = &ctx.things.templates[o.template];
        if crate::game_logic::is_kind_of(thing, "TECH_BUILDING") {
            return Err(not_ported("a tech building leaving a killed team"));
        }
        kill(list, ctx, member)?;
    }
    Ok(())
}

fn not_ported(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{what} is not ported"))
}

/// `createUnitOnTeamAt` and `doCreateObject`: a living object of the name
/// is left alone; the team by name, else a new one; a name is the object's.
fn create_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    thing: &[u8],
    team_name: &[u8],
) -> io::Result<Option<usize>> {
    let old = unit_named(list, name);
    if old.is_some_and(|old| !list.objects[old].effectively_dead) {
        return Ok(None);
    }
    let team = match team_named(list, ctx, team_name) {
        Some(team) => Some(team),
        None => ctx.teams.create_team(team_name, ctx.name_keys),
    };
    let (Some(team), Some(template)) = (team, ctx.things.find_index(thing)) else {
        return Ok(None);
    };
    let made = new_object(list, ctx, template, Some(team), 0)?;
    if !name.is_empty() {
        list.objects[made].name = name.to_vec();
        crate::script_engine::name_new_object(list, made);
    }
    Ok(Some(made))
}

/// `ScriptActions::executeAction`.
pub(crate) fn execute_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    a: &ScriptAction,
) -> io::Result<()> {
    let p = &a.parameters;
    match a.action_type {
        action::MAP_REVEAL_ALL_PERM | action::MAP_REVEAL_ALL_UNDO_PERM => {
            for player in player_or_humans(list, ctx, &p[0].string) {
                if a.action_type == action::MAP_REVEAL_ALL_PERM {
                    list.partition.reveal_map_for_player_permanently(player);
                } else {
                    let count = ctx.players.player_count;
                    list.partition
                        .undo_reveal_map_for_player_permanently(player, count);
                }
            }
            Ok(())
        }
        action::MAP_REVEAL_ALL => {
            for player in player_or_humans(list, ctx, &p[0].string) {
                list.partition.reveal_map_for_player(player);
            }
            Ok(())
        }
        action::MAP_SHROUD_ALL => {
            for player in player_or_humans(list, ctx, &p[0].string) {
                let count = ctx.players.player_count;
                list.partition.shroud_map_for_player(player, count);
            }
            Ok(())
        }
        action::MAP_REVEAL_AT_WAYPOINT => {
            pulse_at_waypoint(list, ctx, a, true);
            Ok(())
        }
        action::MAP_SHROUD_AT_WAYPOINT => {
            pulse_at_waypoint(list, ctx, a, false);
            Ok(())
        }
        action::MAP_REVEAL_PERMANENTLY_AT_WAYPOINT => {
            let name = &p[0].string;
            let e = engine(list);
            if !e.named_reveals.iter().any(|reveal| reveal.name == *name) {
                e.named_reveals.push(crate::script_engine::NamedReveal {
                    name: name.clone(),
                    waypoint: p[1].string.clone(),
                    radius: p[2].real,
                    player: p[3].string.clone(),
                });
            }
            named_reveal(list, ctx, name, true);
            Ok(())
        }
        action::MAP_UNDO_REVEAL_PERMANENTLY_AT_WAYPOINT => {
            let name = &p[0].string;
            named_reveal(list, ctx, name, false);
            engine(list).named_reveals.retain(|reveal| reveal.name != *name);
            Ok(())
        }
        action::MAP_SWITCH_BORDER => {
            crate::partition::set_active_boundary(list, ctx, p[0].int);
            Ok(())
        }
        action::OBJECT_ALLOW_BONUSES => {
            // Each object's bonuses are only applied in a single player game.
            let enable = p[0].int != 0;
            for object in &mut list.objects {
                object.is_receiving_difficulty_bonus = enable;
            }
            engine(list).objects_should_receive_difficulty_bonus = enable;
            Ok(())
        }
        action::OBJECTLIST_ADDOBJECTTYPE => {
            let types = engine(list)
                .object_type_lists
                .entry(p[0].string.clone())
                .or_default();
            types.push(p[1].string.clone());
            Ok(())
        }
        action::OBJECTLIST_REMOVEOBJECTTYPE => {
            let e = engine(list);
            if let Some(types) = e.object_type_lists.get_mut(&p[0].string) {
                if let Some(at) = types.iter().position(|t| *t == p[1].string) {
                    types.remove(at);
                }
                if types.is_empty() {
                    e.object_type_lists.remove(&p[0].string);
                }
            }
            Ok(())
        }
        action::PLAYER_RELATES_PLAYER => {
            let from = player_named(list, ctx, &p[0].string);
            let to = player_named(list, ctx, &p[1].string);
            if let (Some(from), Some(to)) = (from, to) {
                ctx.players.players[from].set_player_relationship(to, relation(p[2].int));
            }
            Ok(())
        }
        action::TEAM_SET_OVERRIDE_RELATION_TO_PLAYER => {
            let team = team_named(list, ctx, &p[0].string);
            let key = ctx.name_keys.name_to_key(&p[1].string);
            let player = ctx.players.find_player_with_name_key(key);
            if let (Some(team), Some(player)) = (team, player) {
                ctx.teams.teams[team]
                    .player_relations
                    .insert(player, relation(p[2].int));
            }
            Ok(())
        }
        action::TEAM_SET_OVERRIDE_RELATION_TO_TEAM => {
            let team = team_named(list, ctx, &p[0].string);
            let other = team_named(list, ctx, &p[1].string);
            if let (Some(team), Some(other)) = (team, other) {
                ctx.teams.teams[team]
                    .team_relations
                    .insert(other, relation(p[2].int));
            }
            Ok(())
        }
        action::TEAM_REMOVE_ALL_OVERRIDE_RELATIONS => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                let team = &mut ctx.teams.teams[team];
                team.player_relations.clear();
                team.team_relations.clear();
            }
            Ok(())
        }
        action::PLAYER_SET_OVERRIDE_RELATION_TO_TEAM
        | action::PLAYER_REMOVE_OVERRIDE_RELATION_TO_TEAM => {
            let key = ctx.name_keys.name_to_key(&p[0].string);
            let player = ctx.players.find_player_with_name_key(key);
            let team = team_named(list, ctx, &p[1].string);
            if let (Some(player), Some(team)) = (player, team) {
                let relations = &mut ctx.players.players[player].team_relations;
                if a.action_type == action::PLAYER_SET_OVERRIDE_RELATION_TO_TEAM {
                    relations.insert(team, relation(p[2].int));
                } else {
                    relations.remove(&team);
                }
            }
            Ok(())
        }
        action::WAREHOUSE_SET_VALUE => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                // SupplyWarehouseDockUpdate::setCashValue; the look of it is
                // the client's.
                let boxes = (p[1].int as f32 / ctx.base_value_per_supply_box as f32).ceil() as i32;
                let found = list.objects[unit].modules.iter_mut().find_map(|m| match &mut m.state {
                    crate::module::ModuleState::Dock(dock) if dock.is_warehouse => Some(dock),
                    _ => None,
                });
                if let Some(dock) = found {
                    dock.boxes_stored = boxes;
                }
            }
            Ok(())
        }
        action::NAMED_SET_TOPPLE_DIRECTION => {
            let e = engine(list);
            if !p[0].string.is_empty() {
                e.topple_directions.insert(p[0].string.clone(), p[1].coord);
            }
            Ok(())
        }
        action::PLAYER_AFFECT_RECEIVING_EXPERIENCE => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].skill_points_modifier = p[1].real;
            }
            Ok(())
        }
        action::PLAYER_EXCLUDE_FROM_SCORE_SCREEN => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].list_in_score_screen = false;
            }
            Ok(())
        }
        // The score screen is the client's.
        action::ENABLE_SCORING | action::DISABLE_SCORING => Ok(()),
        action::PLAYER_ENABLE_BASE_CONSTRUCTION | action::PLAYER_DISABLE_BASE_CONSTRUCTION => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].can_build_base =
                    a.action_type == action::PLAYER_ENABLE_BASE_CONSTRUCTION;
            }
            Ok(())
        }
        action::PLAYER_ENABLE_UNIT_CONSTRUCTION | action::PLAYER_DISABLE_UNIT_CONSTRUCTION => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].can_build_units =
                    a.action_type == action::PLAYER_ENABLE_UNIT_CONSTRUCTION;
            }
            Ok(())
        }
        action::PLAYER_SET_MONEY => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                ctx.players.players[player].money = 0;
                deposit(ctx, player, p[1].int as u32);
            }
            Ok(())
        }
        action::PLAYER_GIVE_MONEY => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                if p[1].int < 0 {
                    let money = &mut ctx.players.players[player].money;
                    *money = money.saturating_sub(p[1].int.unsigned_abs());
                } else {
                    deposit(ctx, player, p[1].int as u32);
                }
            }
            Ok(())
        }
        action::PLAYER_GRANT_SCIENCE => {
            let player = player_named(list, ctx, &p[0].string);
            let science = ctx.name_keys.name_to_key(&p[1].string);
            if let Some(player) = player {
                if ctx.sciences.find(science).is_some_and(|info| info.grantable) {
                    crate::special_power::add_science(list, ctx, player, science)?;
                }
            }
            Ok(())
        }
        action::PLAYER_SET_RANKLEVELLIMIT => {
            list.rank_level_limit = p[0].int;
            Ok(())
        }
        action::PLAYER_SET_RANKLEVEL | action::PLAYER_ADD_RANKLEVEL => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                let mut level = p[1].int;
                if a.action_type == action::PLAYER_ADD_RANKLEVEL {
                    level += ctx.players.players[player].rank_level;
                }
                crate::special_power::set_rank_level(list, ctx, player, level)?;
            }
            Ok(())
        }
        action::PLAYER_SELECT_SKILLSET => {
            if let Some(player) = player_named(list, ctx, &p[0].string) {
                if let Some(ai) = ctx.players.players[player].ai.as_mut() {
                    ai.skillset_selector = usize::try_from(p[1].int - 1).ok();
                }
            }
            Ok(())
        }
        action::SCRIPTING_OVERRIDE_HULK_LIFETIME => {
            list.hulk_max_lifetime_override = if p[0].real < 0.0 {
                -1
            } else {
                (p[0].real * LOGICFRAMES_PER_SECOND) as i32
            };
            Ok(())
        }
        action::TEAM_SET_STATE => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                ctx.teams.teams[team].state.clone_from(&p[1].string);
            }
            Ok(())
        }
        action::NAMED_SET_STEALTH_ENABLED => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                crate::properties::set_script_status(
                    list,
                    unit,
                    crate::properties::OBJECT_STATUS_SCRIPT_UNSTEALTHED,
                    p[1].int == 0,
                    ctx,
                );
            }
            Ok(())
        }
        action::NAMED_SET_HELD => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                if p[1].int != 0 {
                    crate::properties::set_disabled(list, unit, DISABLED_HELD, ctx);
                } else {
                    crate::properties::clear_disabled(list, unit, DISABLED_HELD, ctx);
                }
            }
            Ok(())
        }
        action::NAMED_DAMAGE => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                attempt_damage(list, ctx, unit, &unresistable(p[1].int as f32))?;
            }
            Ok(())
        }
        action::NAMED_KILL => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                kill(list, ctx, unit)?;
            }
            Ok(())
        }
        action::NAMED_DELETE => {
            if let Some(unit) = unit_named(list, &p[0].string) {
                destroy_object(list, ctx, unit)?;
            }
            Ok(())
        }
        action::TEAM_DELETE | action::TEAM_DELETE_LIVING => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                delete_team(list, ctx, team, a.action_type == action::TEAM_DELETE_LIVING)?;
            }
            Ok(())
        }
        action::TEAM_KILL => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                kill_team(list, ctx, team)?;
            }
            Ok(())
        }
        action::DAMAGE_MEMBERS_OF_TEAM => {
            if let Some(team) = team_named(list, ctx, &p[0].string) {
                for member in ctx.teams.teams[team].members.clone() {
                    let o = &list.objects[member];
                    if o.effectively_dead || o.status & crate::object::OBJECT_STATUS_DESTROYED != 0 {
                        continue;
                    }
                    if p[1].real < 0.0 {
                        kill(list, ctx, member)?;
                    } else {
                        attempt_damage(list, ctx, member, &unresistable(p[1].real))?;
                    }
                }
            }
            Ok(())
        }
        action::CREATE_NAMED_ON_TEAM_AT_WAYPOINT | action::CREATE_UNNAMED_ON_TEAM_AT_WAYPOINT => {
            let named = a.action_type == action::CREATE_NAMED_ON_TEAM_AT_WAYPOINT;
            let empty = Vec::new();
            let (name, rest) = if named {
                (&p[0].string, &p[1..])
            } else {
                (&empty, &p[..])
            };
            let made = create_object(list, ctx, name, &rest[0].string, &rest[1].string)?;
            if let (Some(made), Some(location)) = (made, waypoint_location(ctx, &rest[2].string)) {
                set_position(list, ctx, made, location)?;
            }
            Ok(())
        }
        action::CREATE_OBJECT | action::UNIT_SPAWN_NAMED_LOCATION_ORIENTATION => {
            let named = a.action_type == action::UNIT_SPAWN_NAMED_LOCATION_ORIENTATION;
            let empty = Vec::new();
            let (name, rest) = if named {
                (&p[0].string, &p[1..])
            } else {
                (&empty, &p[..])
            };
            let made = create_object(list, ctx, name, &rest[0].string, &rest[1].string)?;
            if let Some(made) = made {
                let angle = rest[3].real;
                crate::object::set_orientation(list, ctx, made, angle)?;
                set_position(list, ctx, made, rest[2].coord)?;
                let thing = &ctx.things.templates[list.objects[made].template];
                if crate::game_logic::is_kind_of(thing, "BLAST_CRATER") {
                    return Err(not_ported("a blast crater made by a script"));
                }
            }
            Ok(())
        }
        // The camera.
        action::MOVE_CAMERA_TO
        | action::SETUP_CAMERA
        | action::ZOOM_CAMERA
        | action::PITCH_CAMERA
        | action::ROTATE_CAMERA
        | action::RESET_CAMERA
        | action::CAMERA_MOD_LOOK_TOWARD
        | action::CAMERA_MOD_SET_FINAL_ZOOM
        | action::CAMERA_MOD_SET_FINAL_PITCH
        | action::CAMERA_MOD_FINAL_LOOK_TOWARD
        | action::CAMERA_MOD_FREEZE_ANGLE
        | action::CAMERA_LOOK_TOWARD_WAYPOINT
        | action::CAMERA_LOOK_TOWARD_OBJECT
        | action::CAMERA_FOLLOW_NAMED
        | action::CAMERA_STOP_FOLLOW
        | action::CAMERA_TETHER_NAMED
        | action::CAMERA_STOP_TETHER_NAMED
        | action::CAMERA_MOTION_BLUR_JUMP
        | action::CAMERA_LETTERBOX_BEGIN
        | action::CAMERA_LETTERBOX_END
        | action::CAMERA_BW_MODE_BEGIN
        | action::CAMERA_BW_MODE_END
        | action::CAMERA_ADD_SHAKER_AT
        | action::CAMERA_FADE_ADD
        | action::CAMERA_FADE_MULTIPLY
        | action::CAMERA_FADE_SUBTRACT
        | action::MOVE_CAMERA_ALONG_WAYPOINT_PATH
        | action::SCREEN_SHAKE
        | action::RESIZE_VIEW_GUARDBAND
        | action::OVERSIZE_TERRAIN
        // Sound and music.
        | action::SPEECH_PLAY
        | action::PLAY_SOUND_EFFECT
        | action::PLAY_SOUND_EFFECT_AT
        | action::SOUND_PLAY_NAMED
        | action::MUSIC_SET_TRACK
        | action::MUSIC_SET_VOLUME
        | action::SOUND_SET_VOLUME
        | action::SPEECH_SET_VOLUME
        | action::SOUND_DISABLE_TYPE
        | action::SOUND_ENABLE_TYPE
        | action::SOUND_ENABLE_ALL
        | action::SOUND_REMOVE_ALL_DISABLED
        | action::SOUND_REMOVE_TYPE
        | action::SOUND_AMBIENT_PAUSE
        | action::SOUND_AMBIENT_RESUME
        | action::AUDIO_OVERRIDE_VOLUME_TYPE
        | action::AUDIO_RESTORE_VOLUME_TYPE
        | action::AUDIO_RESTORE_VOLUME_ALL_TYPE
        | action::RESUME_BACKGROUND_SOUNDS
        | action::SUSPEND_BACKGROUND_SOUNDS
        | action::ENABLE_OBJECT_SOUND
        | action::DISABLE_OBJECT_SOUND
        | action::EVA_SET_ENABLED_DISABLED
        // The radar's events and the screen's text, flashes and input.
        | action::RADAR_CREATE_EVENT
        | action::OBJECT_CREATE_RADAR_EVENT
        | action::TEAM_CREATE_RADAR_EVENT
        | action::RADAR_FORCE_ENABLE
        | action::RADAR_ENABLE
        | action::REFRESH_RADAR
        | action::SHOW_MILITARY_CAPTION
        | action::INGAME_POPUP_MESSAGE
        | action::DISPLAY_COUNTER
        | action::HIDE_COUNTER
        | action::DISPLAY_COUNTDOWN_TIMER
        | action::HIDE_COUNTDOWN_TIMER
        | action::DISABLE_COUNTDOWN_TIMER_DISPLAY
        | action::DISABLE_SPECIAL_POWER_DISPLAY
        | action::ENABLE_SPECIAL_POWER_DISPLAY
        | action::NAMED_HIDE_SPECIAL_POWER_DISPLAY
        | action::NAMED_SHOW_SPECIAL_POWER_DISPLAY
        | action::CAMEO_FLASH
        | action::NAMED_FLASH
        | action::NAMED_FLASH_WHITE
        | action::TEAM_FLASH
        | action::TEAM_FLASH_WHITE
        | action::NAMED_CUSTOM_COLOR
        | action::DISABLE_INPUT
        | action::ENABLE_INPUT
        | action::DISABLE_BORDER_SHROUD
        | action::ENABLE_BORDER_SHROUD
        | action::OPTIONS_SET_OCCLUSION_MODE
        | action::OPTIONS_SET_DRAWICON_UI_MODE
        | action::OPTIONS_SET_PARTICLE_CAP_MODE
        | action::SET_FPS_LIMIT
        | action::DRAW_SKYBOX_BEGIN
        | action::DRAW_SKYBOX_END
        | action::SHOW_WEATHER
        | action::SET_INFANTRY_LIGHTING_OVERRIDE
        | action::RESET_INFANTRY_LIGHTING_OVERRIDE
        | action::DEBUG_MESSAGE_BOX
        | action::DEBUG_STRING => Ok(()),
        _ => {
            let name = ACTION_TEMPLATES
                .get(a.action_type as usize)
                .map_or("?", |template| template.0);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                format!("the script action {name} is not ported"),
            ))
        }
    }
}
