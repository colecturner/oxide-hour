//! `PartitionManager` range iteration order: retail compiles the
//! `FASTER_GCO` branch (reference/ea-PartitionManager.h:75), which visits
//! cells by ascending radius and then in `m_radiusVec[r]` order, and each
//! cell's objects most-recently-intersected first. `SimpleObjectIterator::
//! insert` prepends (reference/ea-SimpleObjectIterator.cpp:73-86) and
//! `first()` reads the head (reference/.../ObjectIter.h:127-131), so
//! `ITER_FASTEST` yields that discovery order reversed. A sorted mode sorts
//! that reversed list with the stable mergesort at
//! reference/ea-SimpleObjectIterator.cpp:153-232 (`<=` at :201), so equal
//! distances keep the reversed discovery order.
//!
//! Both cases run through real update entry points: a propaganda tower's
//! stored scan list (`PropagandaTowerBehavior::doScan`,
//! reference/ea-PropagandaTowerBehavior.cpp:495-557) and a dozer's repair
//! target search (`DozerAIUpdate.cpp:885-928`), whose iterator order decides
//! an exact-distance tie.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{DozerIdle, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Upgrade Upgrade_Prop
  Type = PLAYER
End
FXList FX_Pulse
End
FXList FX_PulseUpgraded
End
Object Propaganda
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PropagandaTowerBehavior ModuleTag_Prop
    Radius = 100
    DelayBetweenUpdates = 0
    PulseFX = FX_Pulse
    UpgradeRequired = Upgrade_Prop
    UpgradedPulseFX = FX_PulseUpgraded
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Supporter
  KindOf = INFANTRY SCORE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object Damaged
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 0
    BoredRange = 1000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

/// A three-player game whose computer player owns whatever a test spawns,
/// on flat ground so the partition has cells to search.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer]
        .default_team
        .expect("the computer's team");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, team);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).expect("a frame");
}

fn dozer_state(list: &ObjectList, dozer: usize) -> &DozerIdle {
    let module = list.objects[dozer]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
        unreachable!("an AI module")
    };
    state.dozer.as_ref().expect("a dozer's primary machine")
}

fn propaganda_inside(list: &ObjectList, tower: usize) -> Vec<iron_dunes_logic::object::ObjectId> {
    let module = list.objects[tower]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::PropagandaTower(_)))
        .expect("a PropagandaTowerBehavior");
    let ModuleState::PropagandaTower(state) = &list.objects[tower].modules[module].state else {
        unreachable!("a PropagandaTowerBehavior");
    };
    state.inside.clone()
}

/// `ITER_FASTEST`: the scan list is built by prepending the iterator's
/// order (`PropagandaTowerBehavior.cpp:500-519`), which reverses the
/// iterator's reverse-discovery order back to discovery order.
///
/// Spawned first, `first` is intersected into its cell last, so it heads
/// the cell's COI list and is discovered first; `second` is discovered
/// second. The iterator yields `second`, `first`, and prepending them
/// stores `first`, `second`.
#[test]
fn fastest_iteration_yields_reverse_discovery_order() {
    with_game(|list, ctx, team| {
        let tower = spawn(list, ctx, b"Propaganda", team, [100.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"Supporter", team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Supporter", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        for _ in 0..5 {
            step(list, ctx);
            if !propaganda_inside(list, tower).is_empty() {
                break;
            }
        }
        assert_eq!(
            propaganda_inside(list, tower),
            vec![list.objects[first].id, list.objects[second].id],
            "the tower's list is the iterator order prepended: discovery order"
        );
    });
}

/// `ITER_SORTED_NEAR_TO_FAR`: the dozer's repair search sorts the reversed
/// discovery order stably (`SimpleObjectIterator.cpp:153-232`), so of two
/// structures at the same exact centre distance the one discovered last
/// comes first, and the strictly-closer record-low keeps it.
#[test]
fn sorted_ties_keep_reverse_discovery_order() {
    with_game(|list, ctx, team| {
        let first = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Damaged", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [100.0, 115.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let mut chosen = None;
        for _ in 0..10 {
            step(list, ctx);
            if let Some(task) = &dozer_state(list, dozer).repair_task {
                chosen = Some(task.target);
                break;
            }
        }
        // Same cell, so the cell's COI head order decides discovery: the
        // first spawned is filled last and heads the list, so it is
        // discovered first. The iterator reverses that, and the stable sort
        // keeps the reversed order on the tie.
        assert_eq!(
            chosen,
            Some(list.objects[second].id),
            "the last discovered of an exact-distance tie is nearest"
        );
        assert_ne!(chosen, Some(list.objects[first].id));
    });
}

type Pulse = (
    iron_dunes_core::name_key::NameKey,
    Option<iron_dunes_logic::object::ObjectId>,
);

/// The tower pulses of the last frame (`FxCause::PropagandaPulse`).
fn pulses(list: &ObjectList) -> Vec<Pulse> {
    list.fx_events
        .iter()
        .filter_map(|e| match e {
            iron_dunes_logic::fx_events::FxEvent::Fx {
                fx,
                cause: iron_dunes_logic::fx_events::FxCause::PropagandaPulse,
                primary,
                ..
            } => Some((*fx, *primary)),
            _ => None,
        })
        .collect()
}

/// `doScan` plays `PulseFX` on the tower each scan ("The act of scanning
/// is when we play our effect"), and `UpgradedPulseFX` once its player has
/// the upgrade (`PropagandaTowerBehavior.cpp:476-481`).
#[test]
fn each_scan_plays_the_pulse_and_the_upgraded_one_after_the_upgrade() {
    with_game(|list, ctx, team| {
        let tower = spawn(list, ctx, b"Propaganda", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let id = list.objects[tower].id;
        let plain = ctx.name_keys.name_to_key(b"FX_Pulse");
        let upgraded = ctx.name_keys.name_to_key(b"FX_PulseUpgraded");
        let mut seen = Vec::new();
        for _ in 0..3 {
            step(list, ctx);
            seen.extend(pulses(list));
        }
        assert!(!seen.is_empty(), "a scan plays the pulse");
        assert!(seen.iter().all(|&p| p == (plain, Some(id))), "{seen:?}");
        let upgrade = ctx
            .upgrades
            .find(b"Upgrade_Prop", ctx.name_keys)
            .expect("the upgrade");
        let mask = iron_dunes_logic::upgrade::template_mask(upgrade);
        let owner = ctx
            .players
            .players
            .iter()
            .position(|p| p.default_team == Some(team))
            .expect("the team's player");
        ctx.players.players[owner].upgrades_completed |= mask;
        let mut after = Vec::new();
        for _ in 0..3 {
            step(list, ctx);
            after.extend(pulses(list));
        }
        assert!(!after.is_empty(), "a scan plays the upgraded pulse");
        assert!(
            after.iter().all(|&p| p == (upgraded, Some(id))),
            "{after:?}"
        );
    });
}
