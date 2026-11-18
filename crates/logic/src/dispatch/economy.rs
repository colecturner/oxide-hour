//! Build, economy and beacon message handlers: see `dispatch/mod.rs` for
//! the contract and `GameLogicDispatch.cpp:1249-1830,1977-1998` for the
//! original cases.

use std::io;

use super::Message;
use crate::command_list::MessageArgument;
use crate::module::ModuleState;
use crate::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::player::{Relationship, VICTORY_NOBUILDINGS, VICTORY_NOUNITS};
use crate::upgrade::controlling_player;

/// `MSG_SET_RALLY_POINT`.
pub const MSG_SET_RALLY_POINT: i32 = 1043;
/// `MSG_PURCHASE_SCIENCE`.
pub const MSG_PURCHASE_SCIENCE: i32 = 1044;
/// `MSG_QUEUE_UPGRADE`.
pub const MSG_QUEUE_UPGRADE: i32 = 1045;
/// `MSG_CANCEL_UPGRADE`.
pub const MSG_CANCEL_UPGRADE: i32 = 1046;
/// `MSG_QUEUE_UNIT_CREATE`.
pub const MSG_QUEUE_UNIT_CREATE: i32 = 1047;
/// `MSG_CANCEL_UNIT_CREATE`.
pub const MSG_CANCEL_UNIT_CREATE: i32 = 1048;
/// `MSG_DOZER_CONSTRUCT`.
pub const MSG_DOZER_CONSTRUCT: i32 = 1049;
/// `MSG_DOZER_CONSTRUCT_LINE`.
pub const MSG_DOZER_CONSTRUCT_LINE: i32 = 1050;
/// `MSG_DOZER_CANCEL_CONSTRUCT`.
pub const MSG_DOZER_CANCEL_CONSTRUCT: i32 = 1051;
/// `MSG_SELL`.
pub const MSG_SELL: i32 = 1052;
/// `MSG_TOGGLE_OVERCHARGE`.
pub const MSG_TOGGLE_OVERCHARGE: i32 = 1078;
/// `MSG_PLACE_BEACON`.
pub const MSG_PLACE_BEACON: i32 = 1089;
/// `MSG_REMOVE_BEACON`.
pub const MSG_REMOVE_BEACON: i32 = 1090;
/// `MSG_SELF_DESTRUCT`.
pub const MSG_SELF_DESTRUCT: i32 = 1093;

/// `OBJECT_STATUS_RECONSTRUCTING` (`Object.h`; `object.rs` does not export
/// it, so the bit is repeated here as the other modules do).
const OBJECT_STATUS_RECONSTRUCTING: u128 = 1 << 21;

fn integer(msg: &Message, index: usize) -> Option<i32> {
    match msg.arguments.get(index) {
        Some(MessageArgument::Integer(value)) => Some(*value),
        _ => None,
    }
}

fn real(msg: &Message, index: usize) -> Option<f32> {
    match msg.arguments.get(index) {
        Some(MessageArgument::Real(value)) => Some(*value),
        _ => None,
    }
}

fn location(msg: &Message, index: usize) -> Option<[f32; 3]> {
    match msg.arguments.get(index) {
        Some(MessageArgument::Location(value)) => Some(*value),
        _ => None,
    }
}

fn object_id(msg: &Message, index: usize) -> Option<ObjectId> {
    match msg.arguments.get(index) {
        Some(MessageArgument::ObjectId(value)) => Some(*value),
        _ => None,
    }
}

fn boolean(msg: &Message, index: usize) -> Option<bool> {
    match msg.arguments.get(index) {
        Some(MessageArgument::Boolean(value)) => Some(*value),
        _ => None,
    }
}

/// `MSG_DOZER_CONSTRUCT`'s and `MSG_DOZER_CONSTRUCT_LINE`'s `PlaceBuilding`
/// following the constructor, for the client: once the template and the
/// constructor are found, whether or not anything was placed.
fn place_building_sound(list: &mut ObjectList, constructor: usize) {
    let id = list.objects[constructor].id;
    list.fx_events.push(crate::fx_events::FxEvent::Sound {
        event: b"PlaceBuilding".to_vec(),
        object: Some(id),
        position: None,
        player: None,
    });
}

/// `getSingleObjectFromSelection`: the first ID in the transient group's
/// `m_memberList`, looked up. The original only debug-asserts a size of
/// one.
fn single_object_from_selection(list: &ObjectList, group: Option<u32>) -> Option<usize> {
    let id = list.ai_groups.group(group?)?.members().first().copied()?;
    list.find(id)
}

/// `TheThingFactory->findByTemplateID`: the template whose `template_id`
/// matches.
fn template_by_id(ctx: &NewObjectContext<'_>, template_id: i32) -> Option<usize> {
    let template_id = u16::try_from(template_id).ok()?;
    ctx.things
        .templates
        .iter()
        .position(|template| template.template_id == template_id)
}

/// `Object::getProductionUpdateInterface` as the module index.
fn production_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    crate::production::production_module(list, ctx, object)
}

/// `AIGroup::add`'s validity test, used when copying the prologue group.
fn group_accepts(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    list.objects[object]
        .modules
        .iter()
        .any(|module| matches!(module.state, ModuleState::Ai(_)))
        || crate::game_logic::is_kind_of(thing, "STRUCTURE")
        || crate::game_logic::is_kind_of(thing, "ALWAYS_SELECTABLE")
}

/// `thisPlayer->getDefaultTeam()` for the beacon or a transfer.
fn default_team(ctx: &NewObjectContext<'_>, player: usize) -> Option<usize> {
    ctx.players.players[player].default_team
}

/// `thisPlayer->getPlayerTemplate()->getBeaconTemplate()` looked up.
fn beacon_template(ctx: &NewObjectContext<'_>, player: usize) -> Option<usize> {
    let template = ctx.players.players[player].template?;
    let beacon = &ctx.player_templates.templates[template].beacon_template;
    if beacon.is_empty() {
        return None;
    }
    ctx.things.find_index(beacon)
}

/// `Player::countObjectsByThingTemplate` for one template with
/// `ignoreDead == FALSE` and `ignoreUnderConstruction == FALSE`.
fn count_objects_by_template(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    template: usize,
) -> i32 {
    let mut count = 0;
    for &prototype in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[prototype].instances {
            for &member in &ctx.teams.teams[team].members {
                if crate::contain::is_equivalent_to(ctx, list.objects[member].template, template) {
                    count += 1;
                }
            }
        }
    }
    count
}

fn kind_of_mask(name: &str) -> u128 {
    1u128
        << iron_dunes_data::thing::KIND_OF_NAMES
            .iter()
            .position(|kind| *kind == name)
            .expect("a KindOf name")
}

/// `VictoryConditions::hasSinglePlayerBeenDefeated`, in the same order as
/// `frame.rs` (which is private to that module).
pub(crate) fn has_single_player_been_defeated(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
) -> bool {
    let conditions = ctx.players.victory_conditions;
    let no_units = conditions & VICTORY_NOUNITS != 0;
    let no_buildings = conditions & VICTORY_NOBUILDINGS != 0;
    if no_units && no_buildings {
        !crate::player::has_any_objects(list, ctx, player)
    } else if no_units {
        !crate::player::has_any_units(list, ctx, player)
    } else if no_buildings {
        let mask = kind_of_mask("STRUCTURE") | kind_of_mask("MP_COUNT_FOR_VICTORY");
        !ctx.players.players[player].has_any_buildings_with(list, ctx.teams, ctx.things, mask)
    } else {
        false
    }
}

/// `Player::transferAssetsFromThat`: every object but its beacons joins
/// `dest`'s default team and its money moves (the copy in
/// `script_actions.rs` is private to that module).
fn transfer_assets_from_that(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    dest: usize,
) -> io::Result<()> {
    let Some(team) = default_team(ctx, dest) else {
        return Ok(());
    };
    let beacon = beacon_template(ctx, source);
    let mut objects = Vec::new();
    for &prototype in &ctx.players.players[source].team_prototypes {
        for &team in &ctx.teams.prototypes[prototype].instances {
            objects.extend_from_slice(&ctx.teams.teams[team].members);
        }
    }
    for object in objects {
        let template = list.objects[object].template;
        if beacon.is_none_or(|b| !crate::contain::is_equivalent_to(ctx, template, b)) {
            crate::capture::set_team(list, ctx, object, team)?;
        }
    }
    let money = std::mem::take(&mut ctx.players.players[source].money);
    let p = &mut ctx.players.players[dest];
    p.money = p.money.wrapping_add(money);
    Ok(())
}

/// `Player::getCurrentSelectionAsAIGroup` into a new group: the live
/// `Squad` objects, selectable, in selection order. The original's
/// `AIGroup::add` re-enters each object, so the dispatcher's prologue
/// group can empty and be destroyed as the copy is made.
fn copy_selection_group(list: &mut ObjectList, ctx: &NewObjectContext<'_>, player: usize) -> u32 {
    let copied = list.ai_groups.create_group();
    let ids: Vec<ObjectId> = list
        .selections
        .current(player)
        .map(|squad| squad.ids().to_vec())
        .unwrap_or_default();
    for id in ids {
        let Some(object) = list.find(id) else {
            continue;
        };
        if crate::dispatch::selection::is_selectable(list, ctx, object)
            && group_accepts(list, ctx, object)
        {
            list.ai_groups.add_member(copied, id);
        }
    }
    copied
}

/// Handle `msg` if its type belongs here.
pub fn handle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
    group: &mut Option<u32>,
) -> io::Result<bool> {
    let player = usize::try_from(msg.player)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "negative player index"))?;
    if player >= ctx.players.players.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("player index {player} is outside the player list"),
        ));
    }
    match msg.kind {
        MSG_SET_RALLY_POINT => {
            let Some(object) = object_id(msg, 0).and_then(|id| list.find(id)) else {
                return Ok(true);
            };
            let Some(destination) = location(msg, 1) else {
                return Ok(true);
            };
            // `doSetRallyPoint`: it builds a temporary `LocomotorSet`, adds
            // `BasicHumanLocomotor` to it, and asks whether that locomotor's
            // surfaces join the object to the chosen point
            // (`GameLogicDispatch.cpp:137-154`). Constructing the locomotor
            // draws its three logic random values, as retail does.
            let key = ctx.name_keys.name_to_key(b"BasicHumanLocomotor");
            let mut locomotor_set = crate::locomotor::LocomotorSet::default();
            locomotor_set.add(key, ctx.locomotors, ctx.frame, ctx.random);
            let surfaces = locomotor_set.valid_surfaces;
            let from = list.objects[object].position;
            if !crate::pathfind::destination::client_safe_quick_does_path_exist(
                list,
                ctx,
                surfaces,
                from,
                destination,
            )? {
                return Ok(true);
            }
            // `ExitInterface::setRallyPoint`: a FlightDeck or spawn-point
            // exit ignores the point, and an object with no exit interface
            // has none to set.
            crate::parking_place::set_rally_point(list, ctx, object, destination);
            Ok(true)
        }
        MSG_PURCHASE_SCIENCE => {
            let Some(science) = integer(msg, 0) else {
                return Ok(true);
            };
            if science == -1 {
                return Ok(true);
            }
            crate::special_power::attempt_to_purchase_science(list, ctx, player, science as u32)?;
            Ok(true)
        }
        MSG_QUEUE_UPGRADE => {
            let Some(upgrade) = integer(msg, 1) else {
                return Ok(true);
            };
            let key = upgrade as u32;
            let Some(upgrade) = ctx
                .upgrades
                .templates
                .iter()
                .rposition(|template| template.name_key == key)
            else {
                return Ok(true);
            };
            // `AIGroup::queueUpgrade`: a member whose player cannot afford
            // the upgrade (`UpgradeCenter::canAffordUpgrade`, asked again
            // for each member after the ones before it have paid) or that
            // has no production update is skipped
            // (`GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:
            // 3068-3107`); `queue_upgrade` makes the other checks.
            let cost = i64::from(ctx.upgrades.templates[upgrade].cost);
            for member in list.ai_groups.member_indices(list, group.unwrap_or(0)) {
                let owner = controlling_player(list, ctx, member);
                if i64::from(ctx.players.players[owner].money) < cost {
                    continue;
                }
                if crate::production::production_module(list, ctx, member).is_none() {
                    continue;
                }
                crate::production::queue_upgrade(list, ctx, member, upgrade)?;
            }
            Ok(true)
        }
        MSG_CANCEL_UPGRADE => {
            let Some(producer) = single_object_from_selection(list, *group) else {
                return Ok(true);
            };
            let Some(upgrade) = integer(msg, 0) else {
                return Ok(true);
            };
            let key = upgrade as u32;
            let Some(upgrade) = ctx
                .upgrades
                .templates
                .iter()
                .rposition(|template| template.name_key == key)
            else {
                return Ok(true);
            };
            if controlling_player(list, ctx, producer) != player {
                return Ok(true);
            }
            let Some(module) = production_module(list, ctx, producer) else {
                return Ok(true);
            };
            crate::production::cancel_upgrade(list, ctx, producer, module, upgrade);
            Ok(true)
        }
        MSG_QUEUE_UNIT_CREATE => {
            let Some(producer) = single_object_from_selection(list, *group) else {
                return Ok(true);
            };
            let Some(unit) = integer(msg, 0).and_then(|id| template_by_id(ctx, id)) else {
                return Ok(true);
            };
            let Some(production_id) = integer(msg, 1) else {
                return Ok(true);
            };
            if production_module(list, ctx, producer).is_none() {
                return Ok(true);
            }
            crate::production::queue_create_unit(list, ctx, producer, unit, production_id as u32);
            Ok(true)
        }
        MSG_CANCEL_UNIT_CREATE => {
            let Some(producer) = single_object_from_selection(list, *group) else {
                return Ok(true);
            };
            let Some(production_id) = integer(msg, 0) else {
                return Ok(true);
            };
            if controlling_player(list, ctx, producer) != player {
                return Ok(true);
            }
            let Some(module) = production_module(list, ctx, producer) else {
                // The original returns here, before the epilogue, so the
                // transient group leaks. Leave it in `ai_groups` and clear
                // only the dispatcher's handle.
                *group = None;
                return Ok(true);
            };
            crate::production::cancel_unit_create(
                list,
                ctx,
                producer,
                module,
                production_id as u32,
            );
            Ok(true)
        }
        MSG_DOZER_CONSTRUCT => {
            let Some(constructor) = single_object_from_selection(list, *group) else {
                return Ok(true);
            };
            let Some(place) = integer(msg, 0).and_then(|id| template_by_id(ctx, id)) else {
                return Ok(true);
            };
            let Some(destination) = location(msg, 1) else {
                return Ok(true);
            };
            let Some(angle) = real(msg, 2) else {
                return Ok(true);
            };
            let owner = controlling_player(list, ctx, constructor);
            crate::ai_player::build_object_now_with_constructor(
                list,
                ctx,
                Some(constructor),
                owner,
                place,
                destination,
                angle,
            )?;
            place_building_sound(list, constructor);
            Ok(true)
        }
        MSG_DOZER_CONSTRUCT_LINE => {
            // The case it shares with `MSG_DOZER_CONSTRUCT`, whose else
            // branch takes the line's end from the fourth argument
            // (`GameLogicDispatch.cpp:1388-1421`).
            let Some(constructor) = single_object_from_selection(list, *group) else {
                return Ok(true);
            };
            let Some(place) = integer(msg, 0).and_then(|id| template_by_id(ctx, id)) else {
                return Ok(true);
            };
            let Some(start) = location(msg, 1) else {
                return Ok(true);
            };
            let Some(angle) = real(msg, 2) else {
                return Ok(true);
            };
            let Some(end) = location(msg, 3) else {
                return Ok(true);
            };
            let owner = controlling_player(list, ctx, constructor);
            crate::ai_player::build_object_line_now(
                list,
                ctx,
                constructor,
                place,
                start,
                end,
                angle,
                owner,
            )?;
            place_building_sound(list, constructor);
            Ok(true)
        }
        MSG_DOZER_CANCEL_CONSTRUCT => {
            let Some(building) = single_object_from_selection(list, *group) else {
                return Ok(true);
            };
            if controlling_player(list, ctx, building) != player {
                return Ok(true);
            }
            if list.objects[building].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
                return Ok(true);
            }
            if list.objects[building].status & OBJECT_STATUS_RECONSTRUCTING == 0 {
                let template = list.objects[building].template;
                let amount = crate::ai_player::calc_cost_to_build(ctx, player, template);
                let p = &mut ctx.players.players[player];
                p.money = p.money.wrapping_add(amount as u32);
            }
            crate::death::kill(list, ctx, building)?;
            Ok(true)
        }
        MSG_SELL => {
            if let Some(group) = *group {
                for member in list.ai_groups.member_indices(list, group) {
                    crate::sell::sell_object(list, ctx, member)?;
                }
            }
            Ok(true)
        }
        MSG_TOGGLE_OVERCHARGE => {
            if let Some(group) = *group {
                // `AIGroup::groupToggleOvercharge`.
                for member in list.ai_groups.member_indices(list, group) {
                    crate::frame_updates::toggle_overcharge(list, ctx, member);
                }
            }
            Ok(true)
        }
        MSG_PLACE_BEACON => {
            let Some(mut pos) = location(msg, 0) else {
                return Ok(true);
            };
            let hi =
                crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
            if pos[0] < 0.0 || pos[1] < 0.0 || pos[0] > hi[0] || pos[1] > hi[1] {
                pos = crate::ocl::find_closest_edge_point(list, ctx, pos);
            }
            let Some(thing) = beacon_template(ctx, player) else {
                return Ok(true);
            };
            if has_single_player_been_defeated(list, ctx, player) {
                return Ok(true);
            }
            let count = count_objects_by_template(list, ctx, player, thing);
            if count >= list.max_beacons_per_player {
                return Ok(true);
            }
            let team = default_team(ctx, player);
            let object = new_object(list, ctx, thing, team, 0)?;
            set_position(list, ctx, object, pos)?;
            list.objects[object].producer = INVALID_ID;
            Ok(true)
        }
        MSG_REMOVE_BEACON => {
            // The original makes its own group from the selection and
            // leaks it when anything is selected; adding the members moves
            // them out of the dispatcher's transient group, which can empty
            // and destroy that one first.
            let selected = copy_selection_group(list, ctx, player);
            let ids: Vec<ObjectId> = list
                .ai_groups
                .group(selected)
                .map(|g| g.members().to_vec())
                .unwrap_or_default();
            for id in ids {
                let Some(beacon) = list.find(id) else {
                    continue;
                };
                let owner = controlling_player(list, ctx, beacon);
                let Some(thing) = beacon_template(ctx, owner) else {
                    continue;
                };
                if crate::contain::is_equivalent_to(ctx, list.objects[beacon].template, thing)
                    && owner == player
                {
                    crate::destroy::destroy_object(list, ctx, beacon)?;
                }
            }
            if list
                .ai_groups
                .group(selected)
                .is_none_or(|group| group.is_empty())
            {
                list.ai_groups.destroy_group(selected);
            }
            Ok(true)
        }
        MSG_SELF_DESTRUCT => {
            let Some(transfer) = boolean(msg, 0) else {
                return Ok(true);
            };
            if !transfer {
                crate::player::kill_player(list, ctx, player)?;
                return Ok(true);
            }
            let mut allied = None;
            let teams = &ctx.teams;
            for other in 0..ctx.players.player_count {
                if other == player {
                    continue;
                }
                let Some(this_team) = default_team(ctx, player) else {
                    continue;
                };
                let Some(other_team) = default_team(ctx, other) else {
                    continue;
                };
                if ctx.players.players[player].get_relationship(teams, other_team)
                    != Relationship::Allies
                    || ctx.players.players[other].get_relationship(teams, this_team)
                        != Relationship::Allies
                {
                    continue;
                }
                if has_single_player_been_defeated(list, ctx, other) {
                    continue;
                }
                allied = Some(other);
                break;
            }
            if let Some(other) = allied {
                transfer_assets_from_that(list, ctx, player, other)?;
                crate::player::kill_player(list, ctx, player)?;
            } else {
                crate::player::kill_player(list, ctx, player)?;
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}
