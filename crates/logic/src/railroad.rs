// Based on EA's RailroadGuideAIUpdate.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `RailroadBehavior`: a train's locomotive and carriages, following a
//! track the locomotive reads from the waypoints, the locomotive pulling
//! each carriage after it.

use crate::art::{condition_bit, object_transform, Matrix3D};
use crate::body::DamageInfo;
use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{
    new_object, set_position, set_transform_matrix, NewObjectContext, ObjectId, ObjectList,
    INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{closest_object_to_position, handle_partition_cell_maintenance};
use crate::pathfind::wall_from_footprint;
use crate::physics::{
    physics, set_has_pitch_roll_yaw, unit_direction_2d, Physics, INVALID_VEL_MAG,
};
use crate::player::Relationship;
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::module_data;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{ModuleData, RailroadBehaviorModuleData};
use iron_dunes_map::map_object::normalize_angle;
use std::io;
use std::rc::Rc;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

/// `FRAMES_UNPULLED_LONG_ENOUGH_TO_UNHITCH`.
const FRAMES_UNPULLED_LONG_ENOUGH_TO_UNHITCH: i32 = 2;

/// The handles and waypoints nothing has been seen at yet.
const FACADE: i32 = 0xfacade;

/// `TrackPoint`: a waypoint of the track, its distances along it and
/// what its name marks it as.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackPoint {
    pub position: [f32; 3],
    pub distance_from_prev: f32,
    pub distance_from_first: f32,
    /// The waypoint the point's segment starts from.
    pub handle: i32,
    pub is_first_point: bool,
    pub is_last_point: bool,
    pub is_tunnel_or_bridge: bool,
    pub is_station: bool,
    pub is_disembark: bool,
    pub is_ping_pong: bool,
}

/// `TrainTrack`, shared by the train's cars.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TrainTrack {
    pub points: Vec<TrackPoint>,
    pub is_looping: bool,
    pub length: f32,
}

/// `RailroadBehavior::PullInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct PullInfo {
    /// 1 forward, -1 backward.
    pub direction: f32,
    pub speed: f32,
    pub track_distance: f32,
    pub tow_hitch_position: [f32; 3],
    pub most_recent_special_point_handle: i32,
    pub previous_waypoint: u32,
    pub current_waypoint: u32,
}

impl PullInfo {
    fn new() -> Self {
        Self {
            direction: 1.0,
            speed: 0.0,
            track_distance: 0.0,
            tow_hitch_position: [0.0; 3],
            most_recent_special_point_handle: FACADE,
            previous_waypoint: FACADE as u32,
            current_waypoint: FACADE as u32,
        }
    }
}

/// `ConductorState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConductorState {
    ApplyBrakes,
    WaitAtStation,
    Accelerate,
    Coast,
}

/// A `RailroadBehavior`'s state: its `PhysicsBehavior` part, which its
/// own update replaces, and the train's.
#[derive(Debug, Clone, PartialEq)]
pub struct Railroad {
    pub physics: Physics,
    pub trailer_id: ObjectId,
    pub conductor: PullInfo,
    pub pull: PullInfo,
    pub track: Option<Rc<TrainTrack>>,
    pub current_point_handle: i32,
    pub wait_at_station_timer: i32,
    pub anchor_waypoint_id: Option<u32>,
    pub carriages_created: bool,
    pub has_ever_been_hitched: bool,
    pub track_data_loaded: bool,
    pub waiting_in_wings: bool,
    pub end_of_line: bool,
    pub is_locomotive: bool,
    pub is_lead_carriage: bool,
    pub wants_to_be_lead_carriage: i32,
    pub disembark: bool,
    pub in_tunnel: bool,
    pub held: bool,
    pub conductor_state: ConductorState,
}

impl Railroad {
    /// The constructor, after `PhysicsBehavior`'s: no track, waiting in
    /// the wings; a locomotive leads and accelerates, a carriage coasts.
    pub(crate) fn new(data: &RailroadBehaviorModuleData) -> Self {
        Self {
            physics: Physics::new(&data.physics),
            trailer_id: INVALID_ID,
            conductor: PullInfo::new(),
            pull: PullInfo::new(),
            track: None,
            current_point_handle: FACADE,
            wait_at_station_timer: 0,
            anchor_waypoint_id: None,
            carriages_created: false,
            has_ever_been_hitched: false,
            track_data_loaded: false,
            waiting_in_wings: true,
            end_of_line: false,
            is_locomotive: data.is_locomotive,
            is_lead_carriage: data.is_locomotive,
            wants_to_be_lead_carriage: 0,
            disembark: false,
            in_tunnel: false,
            held: false,
            conductor_state: if data.is_locomotive {
                ConductorState::Accelerate
            } else {
                ConductorState::Coast
            },
        }
    }
}

/// `findUpdateModule("RailroadBehavior")`: the object's railroad module.
fn railroad_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Railroad(_)))
}

fn data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> &'a RailroadBehaviorModuleData {
    match module_data(list, ctx, object, module) {
        Some(ModuleData::RailroadBehavior(d)) => d,
        _ => unreachable!("a RailroadBehavior module"),
    }
}

/// Takes a car's state out while it works, so its own object can move.
fn take(list: &mut ObjectList, object: usize, module: usize) -> Box<Railroad> {
    match std::mem::replace(
        &mut list.objects[object].modules[module].state,
        ModuleState::Scheduled,
    ) {
        ModuleState::Railroad(r) => r,
        _ => unreachable!("a RailroadBehavior module"),
    }
}

fn put(list: &mut ObjectList, object: usize, module: usize, r: Box<Railroad>) {
    list.objects[object].modules[module].state = ModuleState::Railroad(r);
}

/// `Coord3D::length`, through the double precision square root. Every copy
/// retail inlines in `RailroadGuideAIUpdate.cpp` (VAs 0x6a90a3-0x6ac946)
/// adds `x*x` last, after `z*z` and `y*y`, each partial sum rounded to
/// 24 bits.
fn length(v: [f32; 3]) -> f32 {
    f64::from((v[2] * v[2] + v[1] * v[1]) + v[0] * v[0]).sqrt() as f32
}

/// `AsciiString::endsWith`.
fn ends_with(name: &[u8], suffix: &[u8]) -> bool {
    name.ends_with(suffix)
}

fn their_physics_of(list: &mut ObjectList, other: usize, module: usize) -> &mut Physics {
    match &mut list.objects[other].modules[module].state {
        ModuleState::Physics(p) => p,
        _ => unreachable!("a physics module"),
    }
}

/// `RailroadBehavior::update`, every frame. A locomotive first loads its
/// track ([`load_track_data`]) and, with one, makes its carriages
/// ([`create_carriages`]), once. Without a track it waits. A locomotive
/// accelerates (by the push start, then its acceleration, up to its top
/// speed), brakes toward a station and waits there, the train a wall on
/// the pathfinder until it leaves; a train stopped to let its riders off
/// tells every car's riders, down the train, to leave. A car unpulled
/// long enough leads.
/// The lead coasts (by its friction) unless it is the locomotive,
/// advances along the track (wrapping a looping one), finds its hitch's
/// position there, is pulled to it and pulls its trailer ([`get_pulled`]);
/// a lead past the end of a line would be destroyed, which is not
/// ported. Others count the frames they go unpulled. The drawable is
/// `OVER_WATER` while more than 3 below the ground (in a tunnel), and
/// hidden in the wings or past the end (a client state).
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let d = data(list, ctx, object, module);
    let mut r = take(list, object, module);
    let result = update_car(list, ctx, object, &mut r, d);
    put(list, object, module, r);
    result?;
    let pos = list.objects[object].position;
    let over_water = condition_bit("OVER_WATER");
    let c = &mut list.objects[object].module_conditions;
    if pos[2] < ground_height(ctx.terrain, pos[0], pos[1]) - 3.0 {
        *c |= over_water;
    } else {
        *c &= !over_water;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// The car's trailer, by its own `RailroadBehavior`.
fn trailer_of(list: &ObjectList, object: usize) -> ObjectId {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Railroad(r) => Some(r.trailer_id),
            _ => None,
        })
        .unwrap_or(crate::object::INVALID_ID)
}

/// `RailroadBehavior::makeAWallOutOfThisTrain`, this car (whose state is
/// out of its module, in `r`) and down the train.
fn make_a_wall(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    r: &Railroad,
    on: bool,
) {
    wall_from_footprint(list, ctx, object, on);
    let mut trailer = r.trailer_id;
    while let Some(car) = list.find(trailer) {
        wall_from_footprint(list, ctx, car, on);
        trailer = trailer_of(list, car);
    }
}

/// `RailroadBehavior::disembark`, down the train: each car with a contain
/// module orders all its riders to leave through their AI (`CMD_FROM_AI`,
/// not instantly); then its trailer does the same.
fn disembark(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    r: &Railroad,
) -> io::Result<()> {
    let mut car = Some(object);
    let mut trailer = r.trailer_id;
    while let Some(c) = car {
        // `getContain()` is the object's contain module, whatever its kind;
        // the original has no container-kind test here.
        if crate::contain::has_contain(list, ctx, c) {
            crate::contain::order_all_passengers_to_exit(list, ctx, c, false)?;
        }
        car = list.find(trailer);
        if let Some(next) = car {
            let Some(module) = railroad_module(list, next) else {
                break;
            };
            let ModuleState::Railroad(next) = &list.objects[next].modules[module].state else {
                unreachable!("a RailroadBehavior module");
            };
            trailer = next.trailer_id;
        }
    }
    Ok(())
}

fn update_car(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    r: &mut Railroad,
    d: &RailroadBehaviorModuleData,
) -> io::Result<()> {
    if !r.track_data_loaded && r.is_locomotive {
        load_track_data(list, ctx, object, r)?;
        if r.track.is_some() {
            create_carriages(list, ctx, object, r, d)?;
        }
        r.track_data_loaded = true;
    }
    let Some(track) = r.track.clone() else {
        return Ok(());
    };
    if r.is_locomotive {
        match r.conductor_state {
            ConductorState::ApplyBrakes => {
                r.conductor.speed *= d.braking;
                if r.conductor.speed.abs() < 0.1 {
                    r.conductor.speed = 0.0;
                    r.wait_at_station_timer = d.wait_at_station_time as i32;
                    r.conductor_state = ConductorState::WaitAtStation;
                    make_a_wall(list, ctx, object, r, true);
                    if r.disembark {
                        disembark(list, ctx, object, r)?;
                        r.disembark = false;
                    }
                }
            }
            ConductorState::WaitAtStation => {
                r.wait_at_station_timer -= 1;
                if r.wait_at_station_timer <= 0 && !r.held {
                    r.conductor_state = ConductorState::Accelerate;
                    r.conductor.speed = 0.05 * r.conductor.direction;
                    make_a_wall(list, ctx, object, r, false);
                }
            }
            ConductorState::Accelerate => {
                r.conductor.speed += 0.02 * r.conductor.direction;
                r.conductor.speed *= d.acceleration;
                if r.conductor.speed > d.speed_max {
                    r.conductor.speed = d.speed_max;
                } else if r.conductor.speed < -d.speed_max {
                    r.conductor.speed = -d.speed_max;
                }
            }
            ConductorState::Coast => {}
        }
    }
    if r.wants_to_be_lead_carriage > FRAMES_UNPULLED_LONG_ENOUGH_TO_UNHITCH {
        r.is_lead_carriage = true;
    }
    if r.is_lead_carriage {
        if r.conductor_state == ConductorState::Coast {
            r.conductor.speed *= d.friction;
        }
        r.conductor.track_distance += r.conductor.speed;
        while r.conductor.track_distance > track.length && track.is_looping {
            r.conductor.track_distance -= track.length;
        }
        while r.conductor.track_distance < 0.0 && track.is_looping {
            r.conductor.track_distance += track.length;
        }
        let distance = r.conductor.track_distance;
        r.conductor.tow_hitch_position = find_pos_by_path_distance(r, distance, false)?;
        let conductor = r.conductor.clone();
        let mut pull = r.pull.clone();
        update_position_track_distance(list, ctx, object, r, &conductor, &mut pull)?;
        r.pull = pull;
        pull_trailer(list, ctx, object, r)?;
    } else if r.wants_to_be_lead_carriage <= FRAMES_UNPULLED_LONG_ENOUGH_TO_UNHITCH {
        r.wants_to_be_lead_carriage += 1;
    }
    Ok(())
}

/// The trailer's `getPulled` with the car's pull, or with no trailer the
/// car is the caboose, destroyed at the end of its line.
fn pull_trailer(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    r: &mut Railroad,
) -> io::Result<()> {
    match list.find(r.trailer_id) {
        Some(trailer) => {
            if let Some(m) = railroad_module(list, trailer) {
                get_pulled(list, ctx, trailer, m, &mut r.pull)?;
            }
        }
        None => {
            r.trailer_id = INVALID_ID;
            if r.end_of_line {
                crate::destroy::destroy_object(list, ctx, object)?;
            }
        }
    }
    Ok(())
}

/// `RailroadBehavior::getPulled`: the car is pulled, so it does not
/// want to lead; with a track, it remembers its puller as its conductor
/// (to lead from there should it be let go), takes its place behind it
/// and pulls its own trailer.
fn get_pulled(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    info: &mut PullInfo,
) -> io::Result<()> {
    let mut r = take(list, object, module);
    r.wants_to_be_lead_carriage = 0;
    let result = (|| {
        if r.track.is_none() {
            return Ok(());
        }
        r.conductor = info.clone();
        info.previous_waypoint = info.current_waypoint;
        let mut pull = r.pull.clone();
        update_position_track_distance(list, ctx, object, &mut r, info, &mut pull)?;
        r.pull = pull;
        pull_trailer(list, ctx, object, &mut r)
    })();
    put(list, object, module, r);
    result
}

/// `RailroadBehavior::loadTrackData`: from the waypoint nearest the
/// locomotive (the first of equals, strictly within 99,999.9), the track
/// follows each waypoint's first link, measuring as it goes, until a
/// waypoint without links ends it or the anchor is met again, which makes
/// it loop. A waypoint's name ending in `Tunnel`, `Station`,
/// `Disembark` or `PingPong` marks its point. Without a waypoint there is
/// no track. (A cycle away from the anchor, on which the original would
/// never stop, is an error.)
fn load_track_data(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    r: &mut Railroad,
) -> io::Result<()> {
    if r.track.is_some() {
        return Ok(());
    }
    let waypoints = ctx.terrain.map_or(&[][..], |t| t.waypoints);
    let my_pos = list.objects[object].position;
    let mut closest_distance = 99_999.9f32;
    let mut anchor = None;
    // An anchor a save recorded ("loaded my track data in a prior life")
    // is looked up by its id; only a train that never had one scans.
    if let Some(id) = r.anchor_waypoint_id {
        anchor = waypoints.iter().position(|w| w.id == id);
    } else {
        for (i, w) in waypoints.iter().enumerate() {
            let delta = [0, 1, 2].map(|k| my_pos[k] - w.location[k]);
            if closest_distance > length(delta) {
                closest_distance = length(delta);
                anchor = Some(i);
                r.anchor_waypoint_id = Some(w.id);
            }
        }
    }
    let Some(anchor) = anchor else {
        return Ok(());
    };
    let mut track = TrainTrack::default();
    let first = &waypoints[anchor];
    track.points.push(TrackPoint {
        position: first.location,
        distance_from_prev: 0.0,
        distance_from_first: 0.0,
        handle: first.id as i32,
        is_first_point: true,
        is_last_point: false,
        is_tunnel_or_bridge: ends_with(&first.name, b"Tunnel"),
        is_station: ends_with(&first.name, b"Station"),
        is_disembark: ends_with(&first.name, b"Disembark"),
        is_ping_pong: false,
    });
    let mut scanner = anchor;
    loop {
        let w = &waypoints[scanner];
        let Some(&next) = w.links.first() else {
            break;
        };
        let another = &waypoints[next];
        let delta = [0, 1, 2].map(|k| w.location[k] - another.location[k]);
        let dist = length(delta);
        track.length += dist;
        track.points.push(TrackPoint {
            position: another.location,
            distance_from_prev: dist,
            distance_from_first: track.length,
            handle: w.id as i32,
            is_first_point: false,
            is_last_point: another.links.is_empty(),
            is_tunnel_or_bridge: ends_with(&another.name, b"Tunnel"),
            is_station: ends_with(&another.name, b"Station"),
            is_disembark: ends_with(&w.name, b"Disembark"),
            is_ping_pong: ends_with(&w.name, b"PingPong"),
        });
        scanner = next;
        if scanner == anchor {
            track.is_looping = true;
            break;
        }
        if track.points.len() > waypoints.len() + 1 {
            return Err(unsupported(
                "a train track looping away from its anchor never ends",
            ));
        }
    }
    r.track = Some(Rc::new(track));
    Ok(())
}

/// `PartitionFilterIsValidCarriage`: another object with a railroad that
/// no one has hitched, allied to the car.
fn is_valid_carriage(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    car: usize,
    other: usize,
) -> bool {
    if other == car {
        return false;
    }
    let Some(m) = railroad_module(list, other) else {
        return false;
    };
    let ModuleState::Railroad(rb) = &list.objects[other].modules[m].state else {
        unreachable!("a RailroadBehavior module");
    };
    !rb.has_ever_been_hitched && relationship(list, ctx, car, other) == Relationship::Allies
}

/// The closest valid carriage to the car's hitch (twice its major radius
/// behind it, by centers across the ground, within that distance); a
/// trailer already set is kept.
fn find_close_carriage(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    car: usize,
    trailer_id: ObjectId,
) -> io::Result<Option<usize>> {
    if let Some(trailer) = list.find(trailer_id) {
        return Ok(Some(trailer));
    }
    let o = &list.objects[car];
    let max_radius = o.geometry.major_radius * 2.0;
    let dir = unit_direction_2d(o);
    let mut hitch = o.position;
    hitch[0] += dir[0] * -max_radius;
    hitch[1] += dir[1] * -max_radius;
    closest_object_to_position(list, hitch, max_radius, |other| {
        Ok(is_valid_carriage(list, ctx, car, other))
    })
}

/// `RailroadBehavior::createCarriages`: with a first carriage template
/// that exists, the train's first carriage is the one a map put behind
/// the locomotive, else that template made new on the locomotive's
/// team; produced by the locomotive, it is the trailer, and it hitches
/// the rest the same way ([`hitch_by_proximity`] or
/// [`hitch_by_template`]).
fn create_carriages(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    r: &mut Railroad,
    d: &RailroadBehaviorModuleData,
) -> io::Result<()> {
    let close = find_close_carriage(list, ctx, object, r.trailer_id)?;
    let names = &d.carriage_template_names;
    let template = names.first().and_then(|name| ctx.things.find_index(name));
    if let Some(template) = template {
        let first = match close {
            Some(close) => close,
            None => {
                let team = list.objects[object].team;
                new_object(list, ctx, template, Some(team), 0)?
            }
        };
        let id = list.objects[object].id;
        list.objects[first].producer = id;
        r.trailer_id = list.objects[first].id;
        let track = r.track.clone().expect("a track");
        if let Some(m) = railroad_module(list, first) {
            if close.is_some() {
                hitch_by_proximity(list, ctx, first, m, id, track)?;
            } else {
                hitch_by_template(list, ctx, first, m, id, names, 1, track)?;
            }
        }
    }
    r.carriages_created = true;
    Ok(())
}

/// `RailroadBehavior::hitchNewCarriagebyTemplate`: a carriage (not a
/// locomotive) of a locomotive still there takes the track and is
/// hitched; the next template, if it exists, is made on the locomotive's
/// team, produced by it, as the carriage's trailer, and hitches the next.
#[allow(clippy::too_many_arguments)]
fn hitch_by_template(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    loco_id: ObjectId,
    names: &[Vec<u8>],
    index: usize,
    track: Rc<TrainTrack>,
) -> io::Result<()> {
    let mut r = take(list, object, module);
    let result = (|| {
        if r.is_locomotive {
            return Ok(());
        }
        let Some(locomotive) = list.find(loco_id) else {
            return Ok(());
        };
        r.track = Some(track.clone());
        r.has_ever_been_hitched = true;
        let Some(template) = names.get(index).and_then(|n| ctx.things.find_index(n)) else {
            return Ok(());
        };
        let team = list.objects[locomotive].team;
        let car = new_object(list, ctx, template, Some(team), 0)?;
        list.objects[car].producer = loco_id;
        r.trailer_id = list.objects[car].id;
        if let Some(m) = railroad_module(list, car) {
            hitch_by_template(list, ctx, car, m, loco_id, names, index + 1, track)?;
        }
        Ok(())
    })();
    put(list, object, module, r);
    result
}

/// `RailroadBehavior::hitchNewCarriagebyProximity`: a carriage (not a
/// locomotive) of a locomotive still there takes the track and is
/// hitched; the closest valid carriage behind it, produced by it, is its
/// trailer and hitches the next.
fn hitch_by_proximity(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    loco_id: ObjectId,
    track: Rc<TrainTrack>,
) -> io::Result<()> {
    let mut r = take(list, object, module);
    let result = (|| {
        if r.is_locomotive || list.find(loco_id).is_none() {
            return Ok(());
        }
        r.track = Some(track.clone());
        r.has_ever_been_hitched = true;
        if let Some(close) = find_close_carriage(list, ctx, object, r.trailer_id)? {
            let id = list.objects[object].id;
            list.objects[close].producer = id;
            r.trailer_id = list.objects[close].id;
            if let Some(m) = railroad_module(list, close) {
                hitch_by_proximity(list, ctx, close, m, id, track)?;
            }
        }
        Ok(())
    })();
    put(list, object, module, r);
    result
}

/// `RailroadBehavior::updatePositionTrackDistance`: the car takes its
/// puller's speed and direction, two of its major radii behind it on the
/// track; its hitch and its own position there are found (the latter
/// noting tunnels and stations). It turns about its back, on the ground
/// unless in a tunnel, toward the puller's hitch and moves to the track
/// (`In_Place_Pre_Rotate_Z` of the relative angle between translations,
/// before its transform), then out of a tunnel takes the ground's height
/// there; its partition cells are kept up.
fn update_position_track_distance(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    r: &mut Railroad,
    puller: &PullInfo,
    my: &mut PullInfo,
) -> io::Result<()> {
    if r.track.is_none() {
        return Ok(());
    }
    let hitch_radius = list.objects[object].geometry.major_radius;
    my.track_distance = puller.track_distance - hitch_radius * 2.0;
    my.speed = puller.speed;
    my.direction = puller.direction;
    my.tow_hitch_position = find_pos_by_path_distance(r, my.track_distance, false)?;
    let car_position = find_pos_by_path_distance(r, my.track_distance, true)?;
    let o = &list.objects[object];
    let mut turn = o.position;
    if !r.in_tunnel {
        turn[2] = ground_height(ctx.terrain, turn[0], turn[1]);
    }
    let dir = unit_direction_2d(o);
    turn[0] += dir[0] * -hitch_radius;
    turn[1] += dir[1] * -hitch_radius;
    let delta = [car_position[0] - turn[0], car_position[1] - turn[1]];
    let dx = puller.tow_hitch_position[0] - turn[0];
    let dy = puller.tow_hitch_position[1] - turn[1];
    let desired_angle = iron_dunes_core::fast_math::x87_atan2(dy, dx);
    let transform = object_transform(list, object);
    // `Get_Z_Rotation` returns its `FPATAN` on the x87 stack, so the
    // difference rounds the extended angle's subtraction once to `Real`
    // (`0x6ae804`-`0x6ae810`). Rounding is symmetric, and an exact zero is
    // `+0` as `FSUB` gives it.
    let diff = -iron_dunes_core::fast_math::x87_atan2_diff(
        transform.0[1][0],
        transform.0[0][0],
        desired_angle,
    );
    let rel_angle = normalize_angle(if diff == 0.0 { 0.0 } else { diff })?;
    let tmp = track_turn_matrix(turn, delta, rel_angle);
    let mtx = Matrix3D::multiply(&tmp, &transform);
    let enforce_elevation = ground_height(ctx.terrain, turn[0], turn[1]);
    set_transform_matrix(list, ctx, object, &mtx)?;
    if !r.in_tunnel {
        // The original has no `STICK_TO_TERRAIN_SLOPE` branch: it always
        // writes the ground's height and lets `setPosition` align an object
        // that sticks to the slope.
        let mut pos = list.objects[object].position;
        pos[2] = enforce_elevation;
        set_position(list, ctx, object, pos)?;
    }
    handle_partition_cell_maintenance(list, ctx, object);
    Ok(())
}

/// `updatePositionTrackDistance`'s `tmp(1)`, two translations,
/// `In_Place_Pre_Rotate_Z` and the translation back, as the compiler folds
/// them over the identity (`0x6ae81e`-`0x6ae93a`): the rotation's zero
/// products are gone, so `tmp[0][1]` is `0 - sin` and the z column's tops
/// are `0 - 0` and `0 + 0`, `+0` whatever the angle's quadrant, and the
/// last translation adds the y product before the x one.
fn track_turn_matrix(turn: [f32; 3], delta: [f32; 2], rel_angle: f32) -> Matrix3D {
    let (s, c) = crate::art::sin_cos_x87(rel_angle);
    let t03 = (0.0 + delta[0]) + turn[0];
    let t13 = (0.0 + delta[1]) + turn[1];
    let t01 = 0.0 - s;
    let t10 = 0.0 + s;
    let (nx, ny) = (-turn[0], -turn[1]);
    Matrix3D([
        [c - 0.0, t01, 0.0, (t01 * ny + nx * c) + t03],
        [t10, 0.0 + c, 0.0, (t10 * nx + c * ny) + t13],
        [0.0, 0.0, 1.0, 0.0],
    ])
}

/// `RailroadBehavior::FindPosByPathDistance`: the car is out of the
/// wings. A looping track wraps the distance; another clamps it, before
/// its start waiting in the wings and from its end at the end of the
/// line. The position is that far along the segment the distance falls
/// strictly inside, or else the last point strictly before it (the
/// origin with none); the test is strict, so a non-looping track clamped
/// to its end stops at the point before its last one (whose distance is
/// the length), where the original would read one point past the list.
/// Setting state, the segment's start says whether the car is in a
/// tunnel, and a locomotive crossing onto a new segment brakes for a
/// station, for a disembark point (letting its riders off there), or for
/// a ping-pong point it has not just turned at, turning back. The
/// clickety-clack is a sound.
fn find_pos_by_path_distance(r: &mut Railroad, dist: f32, set_state: bool) -> io::Result<[f32; 3]> {
    let Some(track) = r.track.clone() else {
        return Ok([0.0; 3]);
    };
    let track_length = track.length;
    r.waiting_in_wings = false;
    let mut actual = dist;
    if track.is_looping {
        while actual < 0.0 {
            actual += track_length;
        }
        while actual > track_length {
            actual -= track_length;
        }
    } else {
        if dist < 0.0 {
            r.waiting_in_wings = true;
        } else if dist >= track_length {
            r.end_of_line = true;
        }
        actual = dist.min(track_length).max(0.0);
    }
    let mut pos = [0.0; 3];
    for (i, this) in track.points.iter().enumerate() {
        if this.distance_from_first >= actual {
            continue;
        }
        // The original reads the list's end as a point here; a last
        // point strictly before the distance is where the car stops.
        let Some(next) = track.points.get(i + 1) else {
            return Ok(this.position);
        };
        if next.distance_from_first <= actual {
            pos = this.position;
            continue;
        }
        let handle = this.handle;
        let edge = r.current_point_handle != handle;
        if set_state {
            r.in_tunnel = this.is_tunnel_or_bridge;
            if r.is_locomotive && edge {
                r.current_point_handle = handle;
                if this.is_station {
                    r.conductor_state = ConductorState::ApplyBrakes;
                    r.disembark = false;
                } else if this.is_disembark {
                    r.conductor_state = ConductorState::ApplyBrakes;
                    r.disembark = true;
                } else if this.is_ping_pong
                    && r.conductor.most_recent_special_point_handle != handle
                {
                    r.conductor.most_recent_special_point_handle = handle;
                    r.conductor_state = ConductorState::ApplyBrakes;
                    r.disembark = false;
                    r.conductor.direction = -r.conductor.direction;
                }
            }
        }
        let difference = actual - this.distance_from_first;
        let mut delta = [0, 1, 2].map(|k| next.position[k] - this.position[k]);
        let len = length(delta);
        if len != 0.0 {
            delta = delta.map(|v| v / len);
        }
        return Ok([0, 1, 2].map(|k| this.position[k] + delta[k] * difference));
    }
    Ok(pos)
}

/// `RailroadBehavior::isRailroad`: a car on its track (out of the wings,
/// before the end of its line) at one of the train's ends.
fn is_railroad(r: &Railroad) -> bool {
    r.track.is_some()
        && !r.waiting_in_wings
        && !r.end_of_line
        && (r.is_lead_carriage || r.trailer_id == INVALID_ID)
}

/// `RailroadBehavior::onCollide`. A car in the wings or past the end of
/// its line minds nothing. Against a train's end, a locomotive or a
/// lead car would kill (an error); other cars let it be. A faction or
/// rebuild-hole structure, or a demo trap, would be killed (an error);
/// other structures, and objects without physics, are let be, as are
/// the car's riders (and, at a station, those boarding, which no one
/// is as a game starts). The car's whistle is a sound. Anything else but
/// infantry is shoved out of it, a quarter of the overlap of their
/// major radii (plus 1) along the line between their positions; a
/// waiting or slowly coasting car, or any car that is not the
/// locomotive, lets it be then. Otherwise the locomotive's impact kills
/// at the kill speed, or hurts it by the speed below, and lifts, flings
/// and spins it. The impact's sound is the client's. Nothing has an
/// enter target yet, so none is spared for boarding a waiting train.
pub(crate) fn on_collide(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    other: usize,
) -> io::Result<()> {
    let ModuleState::Railroad(r) = &list.objects[object].modules[module].state else {
        unreachable!("a RailroadBehavior module");
    };
    if r.waiting_in_wings || r.end_of_line {
        return Ok(());
    }
    let (is_locomotive, is_lead) = (r.is_locomotive, r.is_lead_carriage);
    let (state, speed) = (r.conductor_state, r.pull.speed);
    let them_railroad = list.objects[other].modules.iter().any(|m| match &m.state {
        ModuleState::Railroad(rb) => is_railroad(rb),
        _ => false,
    });
    if them_railroad {
        // Rear ended a stranded train, or coasted into another carriage.
        if is_locomotive {
            crate::death::kill(list, ctx, other)?;
        } else if is_lead {
            crate::death::kill(list, ctx, other)?;
            crate::death::kill(list, ctx, object)?;
        }
        return Ok(());
    }
    let them = &ctx.things.templates[list.objects[other].template];
    if is_kind_of(them, "STRUCTURE") {
        let faction = [
            "FS_POWER",
            "FS_FACTORY",
            "FS_BASE_DEFENSE",
            "FS_TECHNOLOGY",
            "REBUILD_HOLE",
        ]
        .iter()
        .any(|k| is_kind_of(them, k));
        let demo_trap = list.objects[other]
            .modules
            .iter()
            .any(|m| matches!(m.state, ModuleState::DemoTrap(_)));
        if faction {
            return crate::death::kill(list, ctx, other);
        }
        if demo_trap {
            // It can only detonate on the train if it is ready.
            if list.objects[other].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
                crate::death::kill(list, ctx, object)?;
            }
            return crate::death::kill(list, ctx, other);
        }
    }
    if physics(list, ctx, other).is_none() {
        return Ok(());
    }
    if list.objects[other].contained_by == Some(object) {
        return Ok(());
    }
    let Some(their_physics) = crate::physics::physics_module(list, ctx, other) else {
        return Ok(());
    };
    let (kill_speed_min, running_garrison_speed_max) = {
        let d = data(list, ctx, object, module);
        (d.kill_speed_min, d.running_garrison_speed_max)
    };
    let infantry = is_kind_of(them, "INFANTRY");
    let (o, t) = (&list.objects[object], &list.objects[other]);
    let (my_loc, their_loc) = (o.position, t.position);
    let mut dlt = [0, 1, 2].map(|k| their_loc[k] - my_loc[k]);
    let dist = length(dlt);
    let overlap = (o.geometry.major_radius + t.geometry.major_radius - dist) + 1.0;
    let len = length(dlt);
    if len != 0.0 {
        dlt = dlt.map(|v| v / len);
    }
    if !infantry {
        let overlap = overlap / 4.0;
        let new_pos = [0, 1, 2].map(|k| their_loc[k] + dlt[k] * overlap);
        set_position(list, ctx, other, new_pos)?;
    }
    let coasting = state == ConductorState::Coast && speed < running_garrison_speed_max;
    if state == ConductorState::WaitAtStation || coasting || !is_locomotive {
        return Ok(());
    }
    // `theirLoc` points at the position just shoved.
    let their_loc = list.objects[other].position;
    let my_dir = unit_direction_2d(&list.objects[object]);
    let delta = [0, 1, 2].map(|k| their_loc[k] - my_loc[k]);
    let len = length(delta);
    let mut delta = if len != 0.0 {
        delta.map(|v| v / len)
    } else {
        delta
    };
    let dot = delta[0] * my_dir[0] + delta[1] * my_dir[1];
    let scale = if list.objects[other].effectively_dead {
        // Debris is run over, not shoved around.
        0.3f32.min(speed * 0.66)
    } else {
        let scale = 1.4f32.min(speed * 0.66);
        if speed >= kill_speed_min {
            // Absolute death to be hit by a train, no survival.
            crate::death::kill(list, ctx, other)?;
            let pitch = ctx.random.real_f32(-0.03, 0.03);
            let roll = ctx.random.real_f32(-0.03, 0.03);
            let p = their_physics_of(list, other, their_physics);
            p.pitch_rate = pitch;
            p.roll_rate = roll;
            set_has_pitch_roll_yaw(p);
        } else {
            let info = DamageInfo {
                damage_type: DAMAGE_TYPE_NAMES
                    .iter()
                    .position(|&n| n == "CRUSH")
                    .expect("the crush damage type"),
                death_type: DEATH_NAMES
                    .iter()
                    .position(|&n| n == "CRUSHED")
                    .expect("the crushed death type"),
                source: Some(object),
                amount: speed * 10.0,
                kill: false,
                status_type: 0,
            };
            crate::body::attempt_damage(list, ctx, other, &info)?;
        }
        scale
    };
    delta = delta.map(|v| v * scale);
    let mut heft = list.objects[other].position;
    heft[2] = heft[2].max(ground_height(ctx.terrain, heft[0], heft[1]) + 2.0);
    set_position(list, ctx, other, heft)?;
    // `speed / 10`: retail multiplies by `0.1f` (0x6ad006).
    delta[2] = ctx.random.real_f32(0.05, speed * 0.1);
    let delta = delta.map(|v| v * dot);
    let p = their_physics_of(list, other, their_physics);
    // getVelocityMagnitude keeps what it works out, and addVelocityTo
    // leaves it standing.
    if p.vel_mag == INVALID_VEL_MAG {
        let [x, y, z] = p.vel;
        p.vel_mag = crate::physics::vel_magnitude_of([x, y, z]);
    }
    // It won't hurl infantry clear across the map.
    if !(infantry && p.vel_mag > 5.0) {
        p.vel = [0, 1, 2].map(|k| p.vel[k] + delta[k]);
    }
    // EA sets these only after an actual impact and after the velocity is
    // added; a waiting or non-locomotive car never gets here.
    p.flags |= crate::physics::ALLOW_TO_FALL
        | crate::physics::ALLOW_BOUNCE
        | crate::physics::APPLY_FRICTION2D_WHEN_AIRBORNE;
    let cross = [my_dir[1], -my_dir[0]];
    let len = length(delta);
    let unit = if len != 0.0 {
        delta.map(|v| v / len)
    } else {
        delta
    };
    let deviation_cog = cross[0] * unit[0] + cross[1] * unit[1];
    if dot > 0.0 {
        p.yaw_rate = deviation_cog * -0.06 * speed;
        set_has_pitch_roll_yaw(p);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_adds_x_last_as_retail_inlines_it() {
        let v = [202.55f32, 33.87, 85.38];
        assert_eq!(length(v).to_bits(), 0x435e_675c);
    }

    /// MD_USA01's trains: a turn in the second quadrant (cosine negative,
    /// sine positive) keeps `+0` above the z axis, where a generic
    /// pre-rotation of the identity gives `cos * 0 - sin * 0 = -0`, and a
    /// zero turn keeps `tmp[0][1]` at `+0` rather than `-sin = -0`.
    #[test]
    fn the_turn_matrix_keeps_retails_positive_zeros() {
        let m = track_turn_matrix([100.0, 50.0, 0.0], [1.0, -2.0], 2.5);
        assert!(m.0[0][0] < 0.0 && m.0[1][0] > 0.0);
        assert_eq!(m.0[0][2].to_bits(), 0);
        assert_eq!(m.0[1][2].to_bits(), 0);
        let m = track_turn_matrix([100.0, 50.0, 0.0], [1.0, -2.0], 0.0);
        assert_eq!(m.0[0][1].to_bits(), 0);
        assert_eq!(m.0[0][3], 101.0 - 100.0);
        assert_eq!(m.0[1][3], 48.0 - 50.0);
        let m = track_turn_matrix([100.0, 50.0, 0.0], [1.0, -2.0], -2.5);
        assert_eq!(m.0[1][2].to_bits(), 0);
    }
}
