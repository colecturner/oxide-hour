//! Round trips of the AI family's layouts: a non-default state saved and
//! loaded into a default one.
use super::port::{Blank, Sx};
use super::*;
use crate::module::{AttackStage, AttackState, GuardStage, GuardState, HuntState};
use iron_dunes_core::xfer::{XferLoad, XferSave};
use std::io::Cursor;

fn save(f: impl FnOnce(&mut dyn Xfer) -> io::Result<()>) -> Vec<u8> {
    let mut x = XferSave::new(Cursor::new(Vec::new()));
    f(&mut x).unwrap();
    x.into_inner().into_inner()
}

fn load(bytes: Vec<u8>, f: impl FnOnce(&mut dyn Xfer) -> io::Result<()>) {
    let len = bytes.len() as u64;
    let mut x = XferLoad::new(Cursor::new(bytes));
    f(&mut x).unwrap();
    assert_eq!(x.into_inner().position(), len, "the whole block is read");
}

fn names() -> NameKeyGenerator {
    NameKeyGenerator::default()
}

fn teams() -> TeamFactory {
    TeamFactory::default()
}

fn cx<'a>(names: &'a NameKeyGenerator, teams: &'a TeamFactory, kind: Kind) -> Cx<'a> {
    Cx {
        names,
        triggers: &[],
        waypoints: &[],
        attack_infos: &[],
        teams,
        kind,
        layer: LAYER_GROUND,
    }
}

fn move_to(seed: f32) -> MoveToState {
    let mut m = MoveToState::blank();
    m.goal_position = [seed, seed + 1.0, seed + 2.0];
    m.waiting_for_path = true;
    m.path_goal_position = [seed * 2.0, 3.0, 4.0];
    m.path_timestamp = 77;
    m.blocked_repath_timestamp = 99;
    m.adjusts_destination = true;
    m
}

fn attack() -> AttackState {
    let mut a = AttackState::blank();
    a.stage = AttackStage::Approach;
    a.goal = 42;
    a.original_victim_pos = [10.0, 20.0, 0.5];
    a.approach_move = move_to(5.0);
    a.initial_approach = true;
    a.prev_victim_pos = [11.0, 21.0, 0.0];
    a.approach_timestamp = 1234;
    a.stop_if_in_range = true;
    a.follow = true;
    a
}

#[test]
fn whole_ai_state_round_trips_through_the_extras() {
    let mut state = AiState::blank();
    state.is_recruitable = true;
    state.current_victim = 17;
    state.desired_speed = 3.25;
    state.last_command_source = CommandSource::Script;
    state.attitude = -1;
    state.next_mood_check_time = 555;
    state.pathfind_goal_cell = [3, -4];
    state.repulsors = [8, 9];
    let mut path = Path::default();
    path.prepend_node([1.0, 2.0, 3.0], 1);
    path.prepend_node([4.0, 5.0, 6.0], 1);
    path.is_optimized = true;
    state.path = Some(path);
    let mut machine = AiMachine::blank();
    machine.sleep_till = 300;
    machine.goal_object = 42;
    machine.goal_path = vec![[1.0, 1.0, 0.0], [2.0, 2.0, 0.0]];
    machine.state = AiStateId::Attack(Box::new(attack()));
    state.machine = Some(machine);
    state.supply_truck = Some(SupplyTruckState::Docking);
    state.number_boxes = 4;
    assert_ne!(state, AiState::blank());

    let bytes = save(|x| state.sx(x));
    let mut loaded = AiState::blank();
    load(bytes, |x| loaded.sx(x));
    assert_eq!(loaded, state);
}

#[test]
fn attack_machine_round_trips_through_the_retail_layout() {
    let (n, t) = (names(), teams());
    let cx = cx(&n, &t, Kind::Plain);
    let mut a = attack();
    let bytes = save(|x| attack_state(x, &cx, &mut a));
    let mut loaded = AttackState::blank();
    load(bytes, |x| attack_state(x, &cx, &mut loaded));
    assert_eq!(loaded.stage, AttackStage::Approach);
    assert_eq!(loaded.goal, 42);
    assert_eq!(loaded.original_victim_pos, a.original_victim_pos);
    assert_eq!(loaded.approach_move, a.approach_move);
    assert_eq!(loaded.prev_victim_pos, a.prev_victim_pos);
    assert_eq!(loaded.approach_timestamp, 1234);
    assert!(loaded.follow && loaded.stop_if_in_range && loaded.initial_approach);
}

#[test]
fn main_machine_round_trips_its_current_state() {
    let (n, t) = (names(), teams());
    let cx = cx(&n, &t, Kind::Plain);
    let mut guard = GuardState::blank();
    guard.stage = GuardStage::Idle;
    guard.next_scan_time = 900;
    guard.target_to_guard = 5;
    guard.nemesis = 6;
    guard.position = [7.0, 8.0, 9.0];
    let mut m = AiMachine::blank();
    m.sleep_till = 12;
    m.goal_object = 5;
    m.goal_position = [1.0, 2.0, 3.0];
    m.goal_path = vec![[4.0, 4.0, 0.0]];
    m.state = AiStateId::Guard(Box::new(guard));
    let bytes = save(|x| ai_machine(x, &cx, &mut m.clone(), false));
    let mut loaded = AiMachine::blank();
    load(bytes, |x| ai_machine(x, &cx, &mut loaded, false));
    assert_eq!(loaded.sleep_till, 12);
    assert_eq!(loaded.goal_object, 5);
    assert_eq!(loaded.goal_position, m.goal_position);
    assert_eq!(loaded.goal_path, m.goal_path);
    let AiStateId::Guard(g) = &loaded.state else {
        panic!("not a guard: {:?}", loaded.state);
    };
    assert_eq!(g.stage, GuardStage::Idle);
    assert_eq!(
        (g.next_scan_time, g.target_to_guard, g.nemesis),
        (900, 5, 6)
    );
    assert_eq!(g.position, [7.0, 8.0, 9.0]);

    let mut hunt = HuntState::blank();
    hunt.attack = Some(Box::new(attack()));
    hunt.next_enemy_scan_time = 31;
    hunt.squad = Some(vec![3, 4]);
    let mut m = AiMachine::blank();
    m.state = AiStateId::Hunt(Box::new(hunt));
    let bytes = save(|x| ai_machine(x, &cx, &mut m.clone(), false));
    let mut loaded = AiMachine::blank();
    load(bytes, |x| ai_machine(x, &cx, &mut loaded, false));
    let AiStateId::Hunt(h) = &loaded.state else {
        panic!("not a hunt: {:?}", loaded.state);
    };
    assert_eq!(h.squad, Some(vec![3, 4]));
    assert_eq!(h.attack.as_ref().map(|a| a.goal), Some(42));
}

#[test]
fn path_round_trips_in_order() {
    let mut p = Path::default();
    for k in 0..4 {
        p.prepend_node([k as f32, 0.0, 0.0], 1);
    }
    p.blocked_by_ally = true;
    let bytes = save(|x| path(x, &mut p.clone()));
    let mut loaded = Path::default();
    load(bytes, |x| path(x, &mut loaded));
    let order = |p: &Path| {
        let mut v = Vec::new();
        let mut n = p.head;
        while let Some(i) = n {
            v.push(p.nodes[i].position);
            n = p.nodes[i].next;
        }
        v
    };
    assert_eq!(order(&loaded), order(&p));
    assert!(loaded.blocked_by_ally);
}
