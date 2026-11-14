// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The port's own layout of its AI state, for the module's extras.
//!
//! The port does not keep `AIUpdateInterface` as retail's state machine of
//! state objects: [`AiState`] holds the current state as an enum with the
//! parts of its states and sub-machines the port models, values it caches,
//! and the instance data of the states retail reuses. Retail's layout
//! carries only the current state of each machine, and the port's states
//! do not map one to one onto retail's state IDs, so the extras carry the
//! whole of the port's AI state, field by field.
//!
//! Each struct's layout names every one of its fields (the destructuring
//! has no `..`), so a field added to the state without a layout here does
//! not compile. Each enum is its variant's index as a byte, then the
//! variant's fields.
use crate::ai::combat_drop::{MoveToBuildingState, RappelState, Rope};
use crate::ai::deliver::{Deliver, DeliverState, DiveState};
use crate::ai::missile::{Missile, MissileState};
use crate::art::Matrix3D;
use crate::locomotor::{Locomotor, LocomotorSet};
use crate::module::{
    AiCommand, AiMachine, AiState, AiStateId, AssaultMember, AssaultTransport, AttackMoveToState,
    AttackStage, AttackState, ChinookFlightStatus, CommandSource, DeployStage, DockStage,
    DockState, DozerAction, DozerBuildTask, DozerIdle, DozerPrimary, EnterState, FlightDeck,
    FlightDeckRunway, FlightDeckSpace, FollowExactState, FollowPathState, FollowWaypointPathState,
    GuardExit, GuardMode, GuardStage, GuardState, GuardTarget, HeliFlightState, HuntState, Jet,
    JetFlightState, LocomotorGoalType, MoveAndDeleteState, MoveAndEvacuateState,
    MoveAndTightenState, MoveAwayFromRepulsorsState, MoveToState, PauseBeforeTakeoffState,
    RailedTransport, SupplyTruckState, TaxiMode, TaxiState, TemporaryState, Turret, TurretState,
    WanderInPlaceState, WanderState,
};
use crate::object_xfer::invalid;
use crate::pathfind::path::{Path, PathNode, PointOnPath};
use iron_dunes_core::xfer::{Xfer, XferMode};
use iron_dunes_data::fields::Coord3D;
use iron_dunes_data::ocl::DeliverPayloadData;
use iron_dunes_data::radius_decal::RadiusDecalTemplate;
use std::io;

/// A value in the port's own layout.
pub(crate) trait Sx {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()>;
}

/// A value a load writes over: what an enum variant's fields start as
/// before they are read.
pub(crate) trait Blank {
    fn blank() -> Self;
}

macro_rules! sx_prim {
    ($($t:ty => $f:ident, $zero:expr;)*) => {$(
        impl Sx for $t {
            fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
                x.$f(self)
            }
        }
        impl Blank for $t {
            fn blank() -> Self {
                $zero
            }
        }
    )*};
}

sx_prim! {
    bool => xfer_bool, false;
    u8 => xfer_unsigned_byte, 0;
    i8 => xfer_byte, 0;
    u16 => xfer_unsigned_short, 0;
    i16 => xfer_short, 0;
    u32 => xfer_unsigned_int, 0;
    i32 => xfer_int, 0;
    i64 => xfer_int64, 0;
    f32 => xfer_real, 0.0;
}

impl Sx for usize {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut v = u32::try_from(*self).map_err(|_| invalid("an index past 32 bits"))?;
        x.xfer_unsigned_int(&mut v)?;
        *self = v as usize;
        Ok(())
    }
}

impl Blank for usize {
    fn blank() -> Self {
        0
    }
}

impl Sx for u128 {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut halves = [(*self >> 64) as u64 as i64, *self as u64 as i64];
        for h in &mut halves {
            x.xfer_int64(h)?;
        }
        *self = (u128::from(halves[0] as u64) << 64) | u128::from(halves[1] as u64);
        Ok(())
    }
}

impl Blank for u128 {
    fn blank() -> Self {
        0
    }
}

impl<T: Sx + Blank> Sx for Option<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut some = self.is_some();
        x.xfer_bool(&mut some)?;
        if !some {
            *self = None;
            return Ok(());
        }
        self.get_or_insert_with(T::blank).sx(x)
    }
}

impl<T> Blank for Option<T> {
    fn blank() -> Self {
        None
    }
}

impl<T: Sx + Blank> Sx for Vec<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        let mut count = u32::try_from(self.len()).map_err(|_| invalid("too long a list"))?;
        x.xfer_unsigned_int(&mut count)?;
        if x.mode() == XferMode::Load {
            self.clear();
            self.resize_with(count as usize, T::blank);
        }
        for v in self.iter_mut() {
            v.sx(x)?;
        }
        Ok(())
    }
}

impl<T> Blank for Vec<T> {
    fn blank() -> Self {
        Vec::new()
    }
}

impl<T: Sx> Sx for Box<T> {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        (**self).sx(x)
    }
}

impl<T: Blank> Blank for Box<T> {
    fn blank() -> Self {
        Box::new(T::blank())
    }
}

impl<T: Sx, const N: usize> Sx for [T; N] {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        for v in self.iter_mut() {
            v.sx(x)?;
        }
        Ok(())
    }
}

impl<T: Blank, const N: usize> Blank for [T; N] {
    fn blank() -> Self {
        std::array::from_fn(|_| T::blank())
    }
}

impl<A: Sx, B: Sx> Sx for (A, B) {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        self.0.sx(x)?;
        self.1.sx(x)
    }
}

impl<A: Blank, B: Blank> Blank for (A, B) {
    fn blank() -> Self {
        (A::blank(), B::blank())
    }
}

impl<A: Sx, B: Sx, C: Sx> Sx for (A, B, C) {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        self.0.sx(x)?;
        self.1.sx(x)?;
        self.2.sx(x)
    }
}

impl<A: Blank, B: Blank, C: Blank> Blank for (A, B, C) {
    fn blank() -> Self {
        (A::blank(), B::blank(), C::blank())
    }
}

impl Sx for Coord3D {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        x.xfer_real(&mut self.x)?;
        x.xfer_real(&mut self.y)?;
        x.xfer_real(&mut self.z)
    }
}

impl Blank for Coord3D {
    fn blank() -> Self {
        Coord3D::default()
    }
}

impl Sx for Matrix3D {
    fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
        self.0.sx(x)
    }
}

impl Blank for Matrix3D {
    fn blank() -> Self {
        Matrix3D([[0.0; 4]; 3])
    }
}

/// A struct's layout: every field in order.
macro_rules! sx_struct {
    ($t:ty { $($f:ident),* $(,)? }) => {
        impl Sx for $t {
            fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
                let Self { $($f),* } = self;
                $( Sx::sx($f, x)?; )*
                Ok(())
            }
        }
        impl Blank for $t {
            fn blank() -> Self {
                Self { $($f: Blank::blank()),* }
            }
        }
    };
}

/// An enum's layout: the variant's tag as a byte, then its fields, each
/// named (a tuple variant's by index). The first variant, tag 0, is the
/// blank one.
macro_rules! sx_enum {
    ($t:ty { $($tag:literal => $v:ident { $($f:tt : $b:ident),* $(,)? }),+ $(,)? }) => {
        impl Sx for $t {
            #[allow(unused_variables)]
            fn sx(&mut self, x: &mut dyn Xfer) -> io::Result<()> {
                let mut tag: u8 = match self { $( Self::$v { .. } => $tag, )+ };
                x.xfer_unsigned_byte(&mut tag)?;
                if x.mode() == XferMode::Load {
                    let current: u8 = match self { $( Self::$v { .. } => $tag, )+ };
                    if current != tag {
                        *self = match tag {
                            $( $tag => Self::$v { $($f: Blank::blank()),* }, )+
                            _ => return Err(invalid(format!(
                                "{} variant {tag}", stringify!($t)
                            ))),
                        };
                    }
                }
                match self {
                    $( Self::$v { $($f: $b),* } => { $( Sx::sx($b, x)?; )* } )+
                }
                Ok(())
            }
        }
        impl Blank for $t {
            #[allow(unreachable_patterns)]
            fn blank() -> Self {
                match 0u8 {
                    $( $tag => Self::$v { $($f: Blank::blank()),* }, )+
                    _ => unreachable!(),
                }
            }
        }
    };
}

sx_struct!(RadiusDecalTemplate {
    name,
    shadow_type,
    min_opacity,
    max_opacity,
    opacity_throb_time,
    color,
    only_visible_to_owning_player,
});

sx_struct!(DeliverPayloadData {
    visible_drop_bone_name,
    visible_sub_object_name,
    visible_payload_template_name,
    dist_to_target,
    pre_open_distance,
    max_attempts,
    drop_offset,
    drop_variance,
    drop_delay,
    fire_weapon,
    self_destruct_object,
    visible_num_bones,
    dive_start_distance,
    dive_end_distance,
    strafing_weapon_slot,
    visible_items_dropped_per_interval,
    inherit_transport_velocity,
    is_parachute_directly,
    exit_pitch_rate,
    strafe_fx,
    strafe_length,
    visible_payload_weapon_template,
    delivery_decal,
    delivery_decal_radius,
});

sx_struct!(Locomotor {
    template,
    braking_factor,
    max_lift,
    max_speed,
    max_accel,
    max_braking,
    max_turn_rate,
    flags,
    close_enough_dist,
    preferred_height,
    preferred_height_damping,
    angle_offset,
    offset_increment,
    donut_timer,
    maintain_pos,
});

sx_struct!(LocomotorSet {
    locomotors,
    valid_surfaces,
    downhill_only,
});

sx_struct!(PathNode {
    position,
    layer,
    can_optimize,
    next,
    prev,
    next_optimized,
    next_optimized_dir,
    next_optimized_dist,
});

sx_struct!(PointOnPath {
    dist_along_path,
    pos_on_path,
    layer,
});

sx_struct!(Path {
    nodes,
    head,
    tail,
    is_optimized,
    blocked_by_ally,
    cpop_in,
    cpop_out,
    cpop_valid,
    cpop_countdown,
    cpop_recent_start,
});

sx_enum!(TurretState {
    0 => Idle {},
    1 => IdleScan {},
    2 => Aim {},
    3 => Fire {},
    4 => Hold {},
    5 => Recenter {},
});

sx_struct!(Turret {
    enabled,
    fires_while_turning,
    angle,
    pitch,
    next_idle_scan,
    sleep_until,
    machine_sleep_till,
    state,
    desired_angle,
    hold_until,
    has_target,
    target_is_position,
    target,
    target_was_set_by_idle_mood,
    force_attacking,
    victim_team,
    positive_sweep,
    enable_sweep_until,
    did_fire,
});

sx_struct!(MoveToState {
    goal_position,
    path_goal_position,
    blocked_repath_timestamp,
    adjusts_destination,
    waiting_for_path,
    try_one_more_repath,
    path_timestamp,
});

sx_struct!(FollowPathState {
    move_to,
    exit_production,
    index,
    adjust_final,
    retry_count,
});

sx_struct!(TemporaryState {
    move_to,
    frame_end,
    is_move_to,
    busy,
    running,
    follow,
});

sx_enum!(CommandSource {
    0 => Player {},
    1 => Script {},
    2 => Ai {},
    3 => Dozer {},
});

sx_enum!(LocomotorGoalType {
    0 => None {},
    1 => PositionOnPath {},
    2 => PositionExplicit { 0: p },
    3 => Angle { 0: a },
});

sx_enum!(AttackStage {
    0 => Aim {},
    1 => Fire {},
    2 => Pursue {},
    3 => Approach {},
});

sx_struct!(AttackState {
    stage,
    goal,
    victim_team,
    original_victim_pos,
    can_turn_in_place,
    set_locomotor,
    pursue_move,
    approach_move,
    initial_pursue,
    initial_approach,
    prev_victim_pos,
    approach_timestamp,
    stop_if_in_range,
    locked_weapon_on_enter,
    follow,
    owner_goal,
});

sx_struct!(MoveAndEvacuateState {
    move_to,
    origin,
    and_exit,
});

sx_struct!(MoveAndDeleteState {
    move_to,
    append_goal_position,
});

sx_struct!(WanderState {
    move_to,
    current_waypoint,
    prior_waypoint,
    group_offset,
    timer,
    wait_frames,
    panic,
});

sx_struct!(WanderInPlaceState {
    move_to,
    origin,
    timer,
    wait_frames,
});

sx_struct!(MoveAwayFromRepulsorsState {
    move_to,
    ok_to_repath_times,
    check_for_path,
});

sx_struct!(MoveAndTightenState {
    move_to,
    ok_to_repath_times,
    check_for_path,
});

sx_struct!(FollowExactState {
    move_to,
    last_waypoint,
});

sx_struct!(HuntState {
    is_area,
    squad,
    next_enemy_scan_time,
    goal,
    attack,
    idle_inited,
});

sx_enum!(DockStage {
    0 => Approach {},
    1 => WaitForClearance {},
    2 => AdvancePosition {},
    3 => MoveToEntry {},
    4 => MoveToDock {},
    5 => ProcessDock {},
    6 => MoveToExit {},
    7 => MoveToRally {},
});

sx_struct!(DockState {
    stage,
    goal,
    approach_position,
    move_to,
    enter_frame,
    next_dock_action_frame,
    drone,
});

sx_struct!(EnterState { move_to, goal });

sx_struct!(AttackMoveToState {
    move_to,
    command_source,
    retry_count,
    frame_to_sleep_until,
    attack,
});

sx_struct!(FollowWaypointPathState {
    move_to,
    current_waypoint,
    prior_waypoint,
    frames_sleeping,
    as_group,
    group_offset,
    append_goal_position,
    attack_follow,
    attack,
});

sx_enum!(GuardMode {
    0 => Normal {},
    1 => WithoutPursuit {},
    2 => FlyingUnitsOnly {},
});

sx_enum!(GuardStage {
    0 => Inner {},
    1 => Return {},
    2 => Idle {},
    3 => Outer {},
    4 => GetCrate {},
    5 => AttackAggressor {},
});

sx_struct!(GuardExit {
    center,
    radius_sqr,
    give_up_frame,
    expires,
});

sx_struct!(GuardState {
    target_to_guard,
    area,
    position,
    nemesis,
    mode,
    stage,
    next_scan_time,
    guardee_pos,
    move_to,
    attack,
    exit,
    tunnel_network,
    enter_goal,
    retaliate,
});

sx_enum!(GuardTarget {
    0 => Position { 0: p },
    1 => Object { 0: o },
    2 => Area { 0: a },
});

sx_enum!(TaxiMode {
    0 => FromHangar {},
    1 => FromParking {},
    2 => ToParking {},
});

sx_struct!(TaxiState { move_to, mode });

sx_struct!(JetFlightState {
    follow,
    landing,
    max_lift,
});

sx_struct!(HeliFlightState {
    path,
    index,
    landing,
});

sx_struct!(PauseBeforeTakeoffState {
    when_takeoff,
    when_transfer,
    waited_for_taxi,
    reset_timer,
    can_turn_in_place,
});

sx_struct!(MoveToBuildingState {
    move_to,
    old_preferred_height,
    new_preferred_height,
    dest_z,
});

sx_struct!(Rope {
    drop_start,
    rope_speed,
    rope_len,
    rope_len_max,
    next_drop_time,
    rappellers,
});

sx_struct!(RappelState {
    rappel_rate,
    dest_z,
    target_is_bldg,
});

sx_enum!(AiStateId {
    0 => Idle {},
    1 => Stateless {},
    2 => Busy {},
    3 => HackInternetUnpacking { frames_remaining: a },
    4 => HackInternet { frames_remaining: a },
    5 => HackInternetPacking { frames_remaining: a },
    6 => ChinookMoveToBuilding { 0: a },
    7 => ChinookCombatDrop { 0: a },
    8 => Rappel { 0: a },
    9 => Face { object: a, can_turn_in_place: b },
    10 => ChinookFlight { dest: a, landing: b },
    11 => Exit { goal: a },
    12 => MoveTo { 0: a },
    13 => ReturningForLanding { 0: a },
    14 => ReturnToDeadAirfield { 0: a },
    15 => CirclingDeadAirfield { check_airfield: a },
    16 => AwaitingRunway { landing: a },
    17 => JetFlight { 0: a },
    18 => HeliFlight { 0: a },
    19 => Taxi { 0: a },
    20 => PauseBeforeTakeoff { 0: a },
    21 => ParkOrient {},
    22 => ReloadAmmo { reload_time: a, reload_done_frame: b },
    23 => FollowPath { 0: a },
    24 => FollowWaypointPath { 0: a },
    25 => AttackMoveTo { 0: a },
    26 => Attack { 0: a },
    27 => Hunt { 0: a },
    28 => Guard { 0: a },
    29 => MoveAndEvacuate { 0: a },
    30 => MoveAndDelete { 0: a },
    31 => Wander { 0: a },
    32 => WanderInPlace { 0: a },
    33 => MoveAwayFromRepulsors { 0: a },
    34 => MoveAndTighten { 0: a },
    35 => FollowWaypointExact { 0: a },
    36 => Enter { 0: a },
    37 => Dock { 0: a },
    38 => Dead {},
});

sx_struct!(AiMachine {
    idle_initial_sleep_offset,
    idle_inited,
    follow_path_adjusts,
    attack_move_instance,
    follow_path_retry_count,
    attack_move_idle_sleep_offset,
    attack_follow_team_idle_sleep_offset,
    attack_follow_individuals_idle_sleep_offset,
    sleep_till,
    state,
    goal_position,
    goal_object,
    goal_path,
    temporary,
});

sx_enum!(DeployStage {
    0 => ReadyToMove {},
    1 => Deploy {},
    2 => ReadyToAttack {},
    3 => Undeploy {},
    4 => AligningTurrets {},
});

sx_enum!(DozerAction {
    0 => PickActionPos {},
    1 => MoveToActionPos {},
    2 => SelectBuildDock {},
    3 => MovingToBuildDock {},
    4 => BuildAtDock {},
    5 => RepairAtDock {},
});

sx_enum!(DozerPrimary {
    0 => Idle {},
    1 => Build { 0: a },
    2 => Repair { 0: a },
});

sx_struct!(DozerBuildTask {
    target,
    order_frame,
    dock_start,
    dock_action,
    dock_end,
});

sx_struct!(DozerIdle {
    idle_too_long_timestamp,
    is_marked_as_idle,
    idle_player_number,
    build_task,
    repair_task,
    primary,
    goal,
    goal_position,
});

sx_enum!(DiveState {
    0 => Pre {},
    1 => Diving {},
    2 => Post {},
});

sx_enum!(DeliverState {
    0 => Approach {},
    1 => Delivering {},
    2 => ConsiderNewApproach {},
    3 => RecoverFromOffMap {},
    4 => HeadOffMap {},
    5 => CleanUp {},
});

sx_struct!(Deliver {
    move_to,
    target,
    data,
    visible_items_delivered,
    previous_distance_sqr,
    free_to_exit,
    accepting_commands,
    dive_state,
    state,
    drop_delay_left,
    did_open,
    number_entries_to_state,
    re_entry_frame,
    facing,
});

sx_enum!(AiCommand {
    0 => Idle {},
    1 => HackInternet {},
    2 => GuardTunnelNetwork { 0: a },
    3 => MoveTo { 0: a },
    4 => MoveToObject { 0: a },
    5 => FollowPath { path: a, ignore: b, exit_production: c },
    6 => FollowWaypointPath { 0: a },
    7 => AttackMove { 0: a },
    8 => Hunt {},
    9 => AttackArea { 0: a },
    10 => Enter { 0: a },
    11 => Exit { target: a },
    12 => AttackPosition { pos: a, max_shots: b },
    13 => Wander { waypoint: a, panic: b },
    14 => WanderInPlace {},
    15 => FollowWaypointPathExact { waypoint: a, as_team: b },
    16 => FollowWaypointPathAsTeam { 0: a },
    17 => AttackObject { victim: a, max_shots: b },
    18 => MoveAwayFromUnit { 0: a },
    19 => Guard { 0: a, 1: b },
    20 => GuardRetaliate { victim: a, position: b },
    21 => AttackTeam { team: a, max_shots: b },
    22 => CombatDrop { target: a, pos: b },
    23 => AttackFollowWaypointPath { waypoint: a, as_team: b, max_shots: c },
    24 => FaceObject { 0: a },
    25 => FacePosition { 0: a },
    26 => GetRepaired { 0: a },
    27 => GetHealed { 0: a },
    28 => Evacuate {},
    29 => Dock { 0: a },
});

sx_struct!(Jet {
    allow_air_loco,
    has_producer_location,
    producer_location,
    return_to_base_frame,
    takeoff_in_progress,
    landing_in_progress,
    taxi_in_progress,
    allow_circling,
    use_special_return_loco,
    has_pending_command,
    allow_interrupt_for_reload,
    choose_taxi_set,
    most_recent_command,
    attack_loco_expire_frame,
    attackers_miss_expire_frame,
    sneaky_offset_when_attacking,
    attacking_locomotor,
    returning_locomotor,
    landing_pos_for_helipad,
});

sx_enum!(MissileState {
    0 => Prelaunch {},
    1 => Launch {},
    2 => Ignition {},
    3 => AttackNoTurn {},
    4 => Attack {},
    5 => Dead {},
    6 => Kill {},
    7 => KillSelf {},
});

sx_struct!(Missile {
    state,
    state_timestamp,
    launcher,
    victim,
    detonation_weapon,
    extra_bonus_flags,
    is_armed,
    fuel_expiration_date,
    no_turn_dist_left,
    prev_pos,
    max_accel,
    is_tracking_target,
    original_target_pos,
    frames_till_decoyed,
    no_damage,
});

sx_struct!(RailedTransport {
    in_transit,
    paths,
    num_paths,
    current_path,
    waypoint_data_loaded,
});

sx_struct!(FlightDeckSpace {
    prep,
    orientation,
    runway,
    object_in_space,
});

sx_struct!(FlightDeckRunway {
    start,
    end,
    landing_start,
    landing_end,
    taxi,
    creation,
    start_orient,
    in_use_by_for_takeoff,
    in_use_by_for_landing,
});

sx_struct!(FlightDeck {
    got_info,
    has_payload,
    spaces,
    runways,
    next_cleanup_frame,
    started_production_frame,
    next_allowed_production_frame,
    healing,
    next_heal_frame,
    designated_command,
});

sx_enum!(SupplyTruckState {
    0 => Busy {},
    1 => Idle {},
    2 => Wanting {},
    3 => Regrouping {},
    4 => Docking {},
});

sx_enum!(ChinookFlightStatus {
    0 => TakingOff {},
    1 => Flying {},
    2 => Landing {},
    3 => Landed {},
    4 => DoingCombatDrop {},
});

sx_struct!(AssaultMember {
    id,
    healing,
    new_member,
});

sx_struct!(AssaultTransport {
    members,
    designated_target,
    is_attack_move,
    attack_move_goal,
    is_attack_object,
    new_occupants_are_new_members,
});

sx_struct!(AiState {
    turrets,
    locomotor_set,
    current_locomotor_set,
    machine,
    next_mood_check_time,
    randomly_offset_mood_check,
    attitude,
    is_recruitable,
    upgraded_locomotors,
    current_locomotor,
    attack_info,
    area_to_guard,
    current_locomotor_known,
    pathfind_goal_cell,
    pathfind_cur_cell,
    destination_layer,
    is_blocked,
    blocked_frames,
    cur_max_blocked_speed,
    is_blocked_and_stuck,
    is_ai_dead,
    is_moving,
    movement_complete,
    waiting_for_path,
    requested_destination,
    is_final_goal,
    is_attack_path,
    requested_victim,
    is_safe_path,
    is_approach_path,
    repulsors,
    path_timestamp,
    queue_for_path_frame,
    desired_speed,
    path_extra_distance,
    last_command_source,
    crate_created,
    path,
    retry_path,
    locomotor_goal,
    bump_speed_limit,
    ignore_obstacle,
    current_victim,
    deploy_stage,
    deploy_frame,
    ignore_collisions_until,
    can_path_through_units,
    move_out_of_way,
    dozer,
    deliver,
    deliver_dive_state,
    completed_waypoint,
    jet,
    missile,
    railed,
    flight_deck,
    supply_truck,
    force_wanting,
    preferred_dock,
    number_boxes,
    worker_as_supply_truck,
    chinook,
    chinook_pending,
    chinook_pending_repair,
    airfield_for_healing,
    chinook_to_land,
    chinook_waiting,
    assault_transport,
    allowed_to_chase,
    hack_pending,
});
