// Based on EA's GameLogic.cpp and SidesList.cpp; see reference/logic.json
// and reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The parts of `GameLogic::startNewGame` ported so far.
use crate::body::{damage_state, BODY_RUBBLE};
use crate::dict::ascii;
use crate::module::ModuleState;
use crate::object::{
    layer_for_destination, new_object, set_layer, set_off_map, set_orientation, set_position,
    set_trigger_area_flags_for_change_in_position, NewObjectContext, ObjectList,
};
use crate::pathfind;
use crate::properties::update_obj_values_from_map_properties;
use crate::terrain::{ground_height, to_angle, Bridge, BridgeInfo, TerrainBridge};
use crate::upgrade::on_build_complete;
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_data::multiplayer::MultiplayerSettings;
use iron_dunes_data::player_template::PlayerTemplateStore;
use iron_dunes_data::thing::{ThingTemplate, KIND_OF_NAMES};
use iron_dunes_map::map_object::{
    normalize_angle, MapObject, FLAG_BRIDGE_POINT1, FLAG_BRIDGE_POINT2, FLAG_DRAWS_IN_MIRROR,
    FLAG_ROAD_POINT1, FLAG_ROAD_POINT2,
};
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io;

/// `MAX_PLAYER_COUNT`: `SidesList::addSide` ignores further sides.
const MAX_SIDES: usize = 16;

/// The observer player `startNewGame` adds to every game, after any
/// multiplayer sides and before `validateSides`: a human side named
/// `ReplayObserver` of the `FactionObserver` template (no faction when
/// there is none), colored as the first multiplayer color, and its
/// singleton team `teamReplayObserver`. The side is dropped when the list
/// is full, but the team is still added. The original crashes without a
/// multiplayer color.
pub fn add_replay_observer(
    sides: &mut SidesList,
    name_keys: &mut NameKeyGenerator,
    player_templates: &mut PlayerTemplateStore,
    multiplayer: &MultiplayerSettings,
) -> io::Result<()> {
    let mut dict = Dict::default();
    set(name_keys, &mut dict, b"playerName", text(b"ReplayObserver"));
    set(
        name_keys,
        &mut dict,
        b"playerIsHuman",
        DictValue::Bool(true),
    );
    let display = "Observer".encode_utf16().collect();
    let display = DictValue::UnicodeString(display);
    set(name_keys, &mut dict, b"playerDisplayName", display);
    let observer = name_keys.name_to_key(b"FactionObserver");
    if let Some(index) = player_templates.find_index(observer, name_keys) {
        let key = player_templates.templates[index].name_key;
        let name = name_keys.key_to_name(key).unwrap_or_default().to_vec();
        set(name_keys, &mut dict, b"playerFaction", text(&name));
    }
    set(name_keys, &mut dict, b"playerAllies", text(b""));
    set(name_keys, &mut dict, b"playerEnemies", text(b""));
    let color = multiplayer
        .colors
        .first()
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no multiplayer color"))?;
    let day = DictValue::Int(color.color as i32);
    set(name_keys, &mut dict, b"playerColor", day);
    let night = DictValue::Int(color.color_night as i32);
    set(name_keys, &mut dict, b"playerNightColor", night);
    set(
        name_keys,
        &mut dict,
        b"multiplayerStartIndex",
        DictValue::Int(0),
    );
    set(
        name_keys,
        &mut dict,
        b"multiplayerIsLocal",
        DictValue::Bool(false),
    );
    if sides.sides.len() < MAX_SIDES {
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }

    let mut team = Dict::default();
    set(
        name_keys,
        &mut team,
        b"teamName",
        text(b"teamReplayObserver"),
    );
    set(name_keys, &mut team, b"teamOwner", text(b"ReplayObserver"));
    set(
        name_keys,
        &mut team,
        b"teamIsSingleton",
        DictValue::Bool(true),
    );
    sides.teams.push(team);
    Ok(())
}

fn set(name_keys: &mut NameKeyGenerator, dict: &mut Dict, name: &[u8], value: DictValue) {
    dict.set(name_keys.name_to_key(name), value);
}

fn text(value: &[u8]) -> DictValue {
    DictValue::AsciiString(value.to_vec())
}

/// `FLAG_ROAD_FLAGS` and `FLAG_BRIDGE_FLAGS`: road and bridge points,
/// which the terrain places.
const ROAD_OR_BRIDGE: i32 =
    FLAG_ROAD_POINT1 | FLAG_ROAD_POINT2 | FLAG_BRIDGE_POINT1 | FLAG_BRIDGE_POINT2;

/// What `startNewGame` does with a map object, in the order it does it.
/// `object` indexes the map objects, `template` the thing factory, and
/// `created` the object list's objects. Positions are on the ground of
/// the new map.
#[derive(Debug, Clone, PartialEq)]
pub enum Placement {
    /// A bridge or a piece to walk on top of a wall, made first, on the
    /// neutral player's default team.
    Bridge {
        object: usize,
        template: usize,
        created: usize,
        position: [f32; 3],
        angle: f32,
    },
    /// An optimized tree: a drawable made and destroyed, nothing in logic.
    Tree {
        object: usize,
        template: usize,
        position: [f32; 3],
        angle: f32,
    },
    /// A prop, or fluff made a prop: handed to the terrain visual.
    Prop {
        object: usize,
        template: usize,
        position: [f32; 3],
        angle: f32,
    },
    /// A logic object, on the team its original owner names, which is
    /// activated.
    Object {
        object: usize,
        template: usize,
        created: usize,
        draws_in_mirror: bool,
        position: [f32; 3],
        angle: f32,
    },
}

/// The settings `startNewGame` reads for placement.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacementOptions {
    /// `GlobalData::m_useTrees` (always on in multiplayer recordings):
    /// shrubbery is skipped without it.
    pub use_trees: bool,
    /// Whether fluff (cleared by building, not a fence) becomes a prop:
    /// unless the static LOD is high, or custom with volumetric shadows,
    /// and always in multiplayer recordings.
    pub force_fluff_to_prop: bool,
}

pub(crate) fn is_kind_of(template: &ThingTemplate, name: &str) -> bool {
    let bit = KIND_OF_NAMES.iter().position(|&n| n == name);
    bit.is_some_and(|bit| template.kind_of & (1 << bit) != 0)
}

fn is_bridge_like(template: &ThingTemplate) -> bool {
    template.is_bridge || is_kind_of(template, "WALK_ON_TOP_OF_WALL")
}

/// `handleNameChange`: two renamed units take their new names (and
/// templates) before the second pass.
fn handle_name_change(object: &mut MapObject) {
    if object.name == b"AmericaTankLeopard" {
        object.name = b"AmericaTankCrusader".to_vec();
    }
    if object.name == b"AmericaVehicleHumVee" {
        object.name = b"AmericaVehicleHumvee".to_vec();
    }
}

/// `TerrainLogic::addBridgeToLogic`: the `Bridge` constructor makes a
/// `GenericBridge` object for the damage system, with no team, at the
/// middle of the bridge's first left and last right corners, takes the
/// map object's properties, and turns it from the from side to the to
/// side (the angle of its left edge). Then the pathfinder gives it the
/// first unused layer above the ground (`addBridge`), the ground once
/// the 14 others are taken. The bridge's towers are not made in the
/// original.
fn add_bridge_to_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bridge: &TerrainBridge,
    object: &MapObject,
) -> io::Result<()> {
    let info = bridge.info;
    let mut logic = Bridge::new(object.name.clone(), info);
    if let Some(template) = ctx.things.find_index(b"GenericBridge") {
        let created = new_object(list, ctx, template, None, 0)?;
        let center = [0, 1, 2].map(|i| (info.from_left[i] + info.to_right[i]) / 2.0);
        set_position(list, ctx, created, center)?;
        logic.object = Some(list.objects[created].id);
        update_obj_values_from_map_properties(list, created, &object.properties, ctx)?;
        let angle = to_angle([
            info.to_left[0] - info.from_left[0],
            info.to_left[1] - info.from_left[1],
        ]);
        set_orientation(list, ctx, created, angle)?;
    }
    logic.layer = list.pathfinder.add_bridge(list.bridges.len());
    list.bridges.push(logic);
    Ok(())
}

/// `TerrainLogic::addLandmarkBridgeToLogic`: the `Bridge` constructor
/// for an object placed on the map: the rectangle of its geometry's radii,
/// turned with it, at its height. If the roads name a bridge for its
/// template, the bridge's four towers ([`create_tower`]) stand off its
/// corners along its width, each by its own major radius (or the last
/// tower's that had a template, from half a cell). Then the pathfinder
/// gives it a layer.
fn add_landmark_bridge_to_logic(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    created: usize,
) -> io::Result<()> {
    let o = &list.objects[created];
    let [x, y, z] = o.position;
    let (half_x, half_y) = (o.geometry.major_radius, o.geometry.minor_radius);
    let (c, s) = (o.orientation.cos(), o.orientation.sin());
    let from_left = [x - half_x * c - half_y * s, y + half_y * c - half_x * s, z];
    let to_left = [x + half_x * c - half_y * s, y + half_y * c + half_x * s, z];
    let from_right = [x - half_x * c + half_y * s, y - half_y * c - half_x * s, z];
    let to_right = [x + half_x * c + half_y * s, y - half_y * c + half_x * s, z];
    let middle = |a: [f32; 3], b: [f32; 3]| [0, 1, 2].map(|i| (a[i] + b[i]) / 2.0);
    let info = BridgeInfo {
        from: middle(from_left, from_right),
        to: middle(to_left, to_right),
        bridge_width: 2.0 * half_y,
        from_left,
        from_right,
        to_left,
        to_right,
    };
    let template = o.template;
    let name = ctx.things.templates[template].name.clone();
    let mut logic = Bridge::new(name.clone(), info);
    logic.object = Some(o.id);
    let road = ctx
        .terrain
        .and_then(|t| t.roads)
        .and_then(|r| r.find_bridge(&name));
    if let Some(road) = road {
        // `Coord2D::normalize`.
        let (vx, vy) = (to_left[0] - to_right[0], to_left[1] - to_right[1]);
        let length = (vx * vx + vy * vy).sqrt();
        let v = if length != 0.0 {
            [vx / length, vy / length]
        } else {
            [vx, vy]
        };
        let corners = [from_left, from_right, to_left, to_right];
        let mut offset = crate::pathfind::PATHFIND_CELL_SIZE_F / 2.0;
        for (kind, corner) in corners.into_iter().enumerate() {
            let tower = ctx.things.find_index(&road.tower_object_name[kind]);
            if let Some(tower) = tower {
                offset = ctx.things.templates[tower].geometry.major_radius;
            }
            // From left, from right, to left, to right.
            let side = if kind % 2 == 0 { offset } else { -offset };
            let pos = [corner[0] + v[0] * side, corner[1] + v[1] * side, corner[2]];
            if let Some(tower) = tower {
                create_tower(list, ctx, created, tower, kind, pos)?;
            }
        }
    }
    logic.layer = list.pathfinder.add_bridge(list.bridges.len());
    list.bridges.push(logic);
    Ok(())
}

/// `Bridge::createTower`: on the bridge's team, at the point, facing
/// away from the bridge's middle at the from end, tied to the bridge and
/// it to the tower. An indestructible bridge's tower is too.
fn create_tower(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bridge: usize,
    template: usize,
    kind: usize,
    pos: [f32; 3],
) -> io::Result<()> {
    let team = Some(list.objects[bridge].team);
    let created = new_object(list, ctx, template, team, 0)?;
    set_position(list, ctx, created, pos)?;
    let orientation = list.objects[bridge].orientation;
    let angle = if kind < 2 {
        orientation + std::f32::consts::PI
    } else {
        orientation
    };
    set_orientation(list, ctx, created, angle)?;
    let (tower_id, bridge_id) = (list.objects[created].id, list.objects[bridge].id);
    for module in &mut list.objects[bridge].modules {
        if let ModuleState::Bridge { towers } = &mut module.state {
            towers[kind] = tower_id;
            break;
        }
    }
    for module in &mut list.objects[created].modules {
        if let ModuleState::BridgeTower { bridge, tower_type } = &mut module.state {
            *bridge = bridge_id;
            *tower_type = kind as u8;
            break;
        }
    }
    if crate::body::is_indestructible(&list.objects[bridge]) {
        crate::body::set_indestructible(list, ctx, created, true);
    }
    Ok(())
}

/// `TerrainLogic::updateBridgeDamageStates`: each bridge takes its
/// object's damage state. A bridge made rubble, or no longer rubble,
/// changes its layer and what stands on it, which is not ported.
fn update_bridge_damage_states(list: &mut ObjectList) -> io::Result<()> {
    for at in (0..list.bridges.len()).rev() {
        let Some(id) = list.bridges[at].object else {
            continue;
        };
        let object = list.find(id).expect("a bridge's object");
        let state = damage_state(list, object);
        let bridge = &mut list.bridges[at];
        if state != bridge.cur_damage_state {
            if state == BODY_RUBBLE || bridge.cur_damage_state == BODY_RUBBLE {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "a bridge made rubble, or repaired, is not ported",
                ));
            }
            bridge.cur_damage_state = state;
        }
    }
    Ok(())
}

/// `startNewGame`'s two passes over the map objects for a new game (not
/// a saved one), after the terrain logic's `newMap`, which adds the
/// terrain's bridges ([`add_bridge_to_logic`]): bridge-like objects
/// first, then the rest, made with [`new_object`] as each is reached.
/// Objects with road or bridge point flags, or without a template, are
/// skipped. A map object's template is the one its name finds
/// (case-sensitive); the original looks it up as the map loads, against
/// the same templates. Not ported yet: the map properties the objects
/// read. Between the passes the pathfinder's
/// cells are classified ([`pathfind::new_map`]); objects of the second
/// pass then run `onBuildComplete`, as if built, and mark their
/// footprints on the cells.
pub fn place_map_objects(
    objects: &mut [MapObject],
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    options: PlacementOptions,
) -> io::Result<Vec<Placement>> {
    let things = ctx.things;
    let mut placements = Vec::new();
    let terrain = ctx.terrain;
    let at = |object: &MapObject| -> io::Result<([f32; 3], f32)> {
        let [x, y, z] = object.location;
        let position = [x, y, z + ground_height(terrain, x, y)];
        Ok((position, normalize_angle(object.angle)?))
    };
    // The terrain logic's newMap, through the client's bridge buffer,
    // adds the bridges the terrain loaded.
    if let Some(terrain) = terrain {
        for bridge in &terrain.bridges {
            add_bridge_to_logic(list, ctx, bridge, &objects[bridge.map_object])?;
        }
        update_bridge_damage_states(list)?;
    }

    let mut templates: Vec<_> = objects.iter().map(|o| things.find_index(&o.name)).collect();
    for (index, object) in objects.iter().enumerate() {
        let Some(template) = templates[index] else {
            continue;
        };
        if object.flags & ROAD_OR_BRIDGE != 0 || !is_bridge_like(&things.templates[template]) {
            continue;
        }
        let team = ctx.players.players[0].default_team;
        let created = new_object(list, ctx, template, team, 0)?;
        let (position, angle) = at(object)?;
        let made = &mut list.objects[created];
        made.orientation = angle;
        made.position = position;
        if position.iter().any(|p| p.abs() > 0.01) {
            set_trigger_area_flags_for_change_in_position(list, ctx, created)?;
            set_off_map(list, ctx, created);
        }
        if things.templates[template].is_bridge {
            add_landmark_bridge_to_logic(list, ctx, created)?;
        }
        if is_kind_of(&things.templates[template], "WALK_ON_TOP_OF_WALL") {
            let id = list.objects[created].id;
            list.pathfinder.add_wall_piece(id);
        }
        update_obj_values_from_map_properties(list, created, &object.properties, ctx)?;
        placements.push(Placement::Bridge {
            object: index,
            template,
            created,
            position,
            angle,
        });
    }

    // The pathfinder's cells are classified before the other objects.
    pathfind::new_map(list, ctx);

    for (index, object) in objects.iter_mut().enumerate() {
        if object.flags & ROAD_OR_BRIDGE != 0 {
            continue;
        }
        let name = object.name.clone();
        handle_name_change(object);
        if object.name != name {
            templates[index] = things.find_index(&object.name);
        }
        let Some(template) = templates[index] else {
            continue;
        };
        let thing = &things.templates[template];
        if is_bridge_like(thing) || (is_kind_of(thing, "SHRUBBERY") && !options.use_trees) {
            continue;
        }
        let (position, angle) = at(object)?;
        if is_kind_of(thing, "OPTIMIZED_TREE") {
            placements.push(Placement::Tree {
                object: index,
                template,
                position,
                angle,
            });
            continue;
        }
        let fluff = is_kind_of(thing, "CLEARED_BY_BUILD") && thing.fence_width == 0.0;
        if is_kind_of(thing, "PROP") || (fluff && options.force_fluff_to_prop) {
            placements.push(Placement::Prop {
                object: index,
                template,
                position,
                angle,
            });
            continue;
        }
        let key = ctx.name_keys.name_to_key(b"originalOwner");
        let owner = ascii(&object.properties, key).unwrap_or_default();
        let team = ctx.players.validate_team(&owner, ctx.teams, ctx.name_keys);
        let created = new_object(list, ctx, template, team, 0)?;
        let made = &mut list.objects[created];
        // The drawable is mirrored by the map flag or the made object's
        // kind, which a build variation can change.
        let made_thing = &things.templates[made.template];
        let draws_in_mirror = object.flags & FLAG_DRAWS_IN_MIRROR != 0
            || is_kind_of(made_thing, "CAN_CAST_REFLECTIONS");
        made.orientation = angle;
        made.position = position;
        // setOrientation and setPosition move a payload's riders with it,
        // and the position puts a unit on the pathfinder's cells.
        let moved = position.iter().any(|p| p.abs() > 0.01);
        if moved || angle.abs() > 0.01 {
            crate::contain::redeploy_occupants(list, ctx, created)?;
        }
        if moved {
            set_trigger_area_flags_for_change_in_position(list, ctx, created)?;
            set_off_map(list, ctx, created);
        }
        update_obj_values_from_map_properties(list, created, &object.properties, ctx)?;
        // The layer nearest its height.
        let layer = layer_for_destination(list, ctx, position)?;
        set_layer(list, ctx, created, layer)?;
        // Made as if built.
        on_build_complete(list, created, ctx)?;
        // The original activates the team it asked for, which is null
        // (and crashes) where validateTeam finds none.
        if let Some(team) = team {
            ctx.teams.teams[team].active = true;
        }
        pathfind::add_object_to_pathfind_map(list, ctx, created);
        placements.push(Placement::Object {
            object: index,
            template,
            created,
            draws_in_mirror,
            position,
            angle,
        });
    }
    Ok(placements)
}
