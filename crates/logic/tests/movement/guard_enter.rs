// `AIGuardMachine::lookForInnerTarget`'s EnterGuard branch and
// `AIGuardInnerState`'s enter path: an enter guard looks for something it
// may enter (`PartitionFilterPossibleToEnter`) and, with `HijackGuard`, an
// enemy vehicle its hijack crate accepts
// (`PartitionFilterPossibleToHijack`), then runs an `AIEnterState` for the
// closest match. A guard without EnterGuard keeps the attack search
// (AIGuard.cpp, PartitionManager.cpp, ActionManager.cpp).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::guard::ai_guard;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiStateId, CommandSource, GuardMode, GuardStage, GuardState, GuardTarget, ModuleState,
};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `DISABLED_UNMANNED` (bit 5), which `PhysicsBehavior` holds privately.
const DISABLED_UNMANNED: u32 = 1 << 5;
/// `Object.cpp`'s `FOREVER`, the frame `setDisabled` disables until.
const FOREVER: u32 = 0x3fff_ffff;

// `MinSpeed` is zero on the synthetic locomotor: a positive least speed on
// `TWO_LEGS` currently recurses through `move_towards_position_legs` ->
// `move_towards_angle` -> `move_towards_position` in `ai/locomotion.rs`,
// which is outside this task's files. The guard/enter behavior under test
// does not depend on it.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Rifle
  AttackRange = 200.0
  PrimaryDamage = 10.0
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Locomotor Treads
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TREADS
End
Object GLAInfantryHijacker
  KindOf = INFANTRY
  TransportSlotCount = 1
  VisionRange = 250
  EnterGuard = Yes
  HijackGuard = Yes
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = ConvertToHijackedVehicleCrateCollide ModuleTag_Hijack
  End
  Locomotor = SET_NORMAL Legs
End
Object EnterGuardNoHijack
  KindOf = INFANTRY
  TransportSlotCount = 1
  VisionRange = 250
  EnterGuard = Yes
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
End
Object GLAVehicleTechnical
  KindOf = VEHICLE
  VisionRange = 0
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Treads
End
Object EnemyRifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  VisionRange = 250
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  VisionRange = 250
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
End
Object NeutralBunker
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 0
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
End
Object NeutralRock
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 0
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// The neutral player, a human and a computer, all America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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
    Game {
        data,
        players,
        teams,
    }
}

/// A game on a flat 41x41 map, with the pathfinder, partition and teams
/// ready. The guard ranges are exact (no modifier), and a scan happens every
/// frame so a test does not depend on the random scan offsets.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.ai_data.guard_inner_modifier_ai = 1.0;
    data.ai_data.guard_inner_modifier_human = 1.0;
    data.ai_data.guard_outer_modifier_ai = 1.0;
    data.ai_data.guard_outer_modifier_human = 1.0;
    data.ai_data.guard_enemy_scan_rate = 1;
    data.ai_data.guard_enemy_return_scan_rate = 1;
    data.ai_data.guard_chase_unit_frames = 30;
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.name.as_slice() == b"Computer")
        .expect("the named computer player");
    assert_ne!(computer, 0);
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
    let mut keys = std::mem::take(&mut data.name_keys);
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
        force_idle_frames: 0,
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
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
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

fn set_enemies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Enemies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Enemies);
}

/// `setDisabled( DISABLED_UNMANNED )`, as the KILL_PILOT/snipe path leaves it.
fn disable_unmanned(list: &mut ObjectList, object: usize) {
    list.objects[object].disabled_till_frame[5] = FOREVER;
    list.objects[object].disabled_mask |= DISABLED_UNMANNED;
}

fn ai(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiState {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai
}

fn guard_of(list: &ObjectList, object: usize) -> Option<GuardState> {
    match &ai(list, object).machine.as_ref()?.state {
        AiStateId::Guard(guard) => Some((**guard).clone()),
        _ => None,
    }
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames: usize) {
    for _ in 0..frames {
        pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
        update_objects(list, ctx).unwrap();
    }
}

/// Drive the guard until its inner state has started entering the object
/// with this id, returning that state. Panics if it never starts.
fn guard_until_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    id: ObjectId,
) -> GuardState {
    for _ in 0..300 {
        pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
        update_objects(list, ctx).unwrap();
        if let Some(guard) = guard_of(list, object) {
            if guard.enter_goal == id {
                return guard;
            }
        }
    }
    panic!("the guard never started entering its target");
}

#[test]
fn a_hijack_guard_enters_an_unmanned_enemy_vehicle() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let hijacker = spawn(
            list,
            ctx,
            b"GLAInfantryHijacker",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let technical = spawn(
            list,
            ctx,
            b"GLAVehicleTechnical",
            computer_team,
            [130.0, 100.0, 0.0],
        );
        let technical_id = list.objects[technical].id;
        disable_unmanned(list, technical);
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, hijacker).unwrap();
        ai_guard(
            list,
            ctx,
            hijacker,
            module,
            GuardTarget::Position([100.0, 100.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();

        let guard = guard_until_enter(list, ctx, hijacker, technical_id);
        assert_eq!(guard.nemesis, technical_id);
        assert_eq!(guard.stage, GuardStage::Inner);
        // `m_enterState->getMachine()->setGoalObject(nemesis)` and the
        // guard's own goal; the nested state lives on the guard machine,
        // which is still `AI_GUARD`.
        assert_eq!(
            ai(list, hijacker).machine.as_ref().unwrap().goal_object,
            technical_id
        );
        assert!(matches!(
            ai(list, hijacker).machine.as_ref().unwrap().state,
            AiStateId::Guard(_)
        ));
        assert!(guard.attack.is_none());
    });
}

#[test]
fn an_enter_in_progress_is_not_rescanned_and_enemy_infantry_is_not_chosen() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let hijacker = spawn(
            list,
            ctx,
            b"GLAInfantryHijacker",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let infantry = spawn(
            list,
            ctx,
            b"EnemyRifleman",
            computer_team,
            [115.0, 100.0, 0.0],
        );
        let technical = spawn(
            list,
            ctx,
            b"GLAVehicleTechnical",
            computer_team,
            [130.0, 100.0, 0.0],
        );
        let infantry_id = list.objects[infantry].id;
        let technical_id = list.objects[technical].id;
        disable_unmanned(list, technical);
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, hijacker).unwrap();
        ai_guard(
            list,
            ctx,
            hijacker,
            module,
            GuardTarget::Position([100.0, 100.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();

        let guard = guard_until_enter(list, ctx, hijacker, technical_id);
        assert_eq!(guard.nemesis, technical_id);
        assert_ne!(guard.nemesis, infantry_id);

        // A closer unmanned vehicle appears, but the enter state runs on;
        // the guard does not look for a target again while it enters.
        let closer = spawn(
            list,
            ctx,
            b"GLAVehicleTechnical",
            computer_team,
            [120.0, 100.0, 0.0],
        );
        disable_unmanned(list, closer);
        partition::update(list, ctx).unwrap();
        run(list, ctx, 1);
        let guard = guard_of(list, hijacker).expect("still guarding");
        assert_eq!(guard.stage, GuardStage::Inner);
        assert_eq!(guard.enter_goal, technical_id);
        assert_ne!(guard.nemesis, list.objects[closer].id);
        assert_eq!(list.objects[hijacker].contained_by, None);
    });
}

#[test]
fn an_enter_guard_without_a_candidate_keeps_guarding_without_an_error() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let hijacker = spawn(
            list,
            ctx,
            b"GLAInfantryHijacker",
            human_team,
            [100.0, 100.0, 0.0],
        );
        // An enemy infantry has nothing to enter and is not a hijack target.
        spawn(
            list,
            ctx,
            b"EnemyRifleman",
            computer_team,
            [115.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, hijacker).unwrap();
        ai_guard(
            list,
            ctx,
            hijacker,
            module,
            GuardTarget::Position([100.0, 100.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();

        run(list, ctx, 120);
        let guard = guard_of(list, hijacker).expect("still guarding");
        assert_eq!(guard.stage, GuardStage::Idle);
        assert_eq!(guard.nemesis, INVALID_ID);
        assert_eq!(guard.enter_goal, INVALID_ID);
    });
}

#[test]
fn a_non_hijack_enter_guard_takes_a_neutral_container_but_not_a_neutral_rock() {
    with_game(|list, ctx, human, _computer| {
        let human_team = team(ctx, human);
        let neutral_team = team(ctx, 0);
        let guarder = spawn(
            list,
            ctx,
            b"EnterGuardNoHijack",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let rock = spawn(list, ctx, b"NeutralRock", neutral_team, [120.0, 100.0, 0.0]);
        let bunker = spawn(
            list,
            ctx,
            b"NeutralBunker",
            neutral_team,
            [160.0, 100.0, 0.0],
        );
        let rock_id = list.objects[rock].id;
        let bunker_id = list.objects[bunker].id;
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, guarder).unwrap();
        ai_guard(
            list,
            ctx,
            guarder,
            module,
            GuardTarget::Position([100.0, 100.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();

        let guard = guard_until_enter(list, ctx, guarder, bunker_id);
        assert_eq!(guard.nemesis, bunker_id);
        assert_ne!(guard.nemesis, rock_id);
        assert_eq!(guard.stage, GuardStage::Inner);
    });
}

#[test]
fn a_guard_without_enter_guard_still_attacks() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let rifleman = spawn(list, ctx, b"Rifleman", human_team, [100.0, 100.0, 0.0]);
        let enemy = spawn(
            list,
            ctx,
            b"EnemyRifleman",
            computer_team,
            [130.0, 100.0, 0.0],
        );
        let enemy_id = list.objects[enemy].id;
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, rifleman).unwrap();
        ai_guard(
            list,
            ctx,
            rifleman,
            module,
            GuardTarget::Position([100.0, 100.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();

        let mut attacked = false;
        for _ in 0..300 {
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            update_objects(list, ctx).unwrap();
            if let Some(guard) = guard_of(list, rifleman) {
                if guard.attack.as_ref().is_some_and(|a| a.goal == enemy_id) {
                    assert_eq!(guard.stage, GuardStage::Inner);
                    assert_eq!(guard.nemesis, enemy_id);
                    assert_eq!(guard.enter_goal, INVALID_ID);
                    attacked = true;
                    break;
                }
            }
        }
        assert!(attacked);
    });
}

/// `DISABLED_UNDERPOWERED` (bit 6), as a power outage leaves a unit.
const DISABLED_UNDERPOWERED: u32 = 1 << 6;

#[test]
fn a_disabled_unit_ignores_a_guard_order() {
    // `AIUpdateInterface::privateGuardPosition` and its kin return at
    // `!getObject()->isMobile()`, and `Object::isMobile` is false for any
    // disabled object (`ea-AIUpdate.cpp:4040-4044`, `ea-Object.cpp:2902-2911`).
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let rifleman = spawn(list, ctx, b"Rifleman", human_team, [100.0, 100.0, 0.0]);
        list.objects[rifleman].disabled_till_frame[6] = FOREVER;
        list.objects[rifleman].disabled_mask |= DISABLED_UNDERPOWERED;
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, rifleman).unwrap();
        ai_guard(
            list,
            ctx,
            rifleman,
            module,
            GuardTarget::Position([100.0, 100.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();
        assert!(guard_of(list, rifleman).is_none());
        run(list, ctx, 5);
        assert!(guard_of(list, rifleman).is_none());
    });
}
