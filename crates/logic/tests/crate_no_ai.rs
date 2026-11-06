// `ConvertToCarBombCrateCollide` and
// `ConvertToHijackedVehicleCrateCollide` without an AI: the original's
// `if (ai && ai->getGoalObject() != other)` guard is skipped, so a valid
// target is converted. The AI-present idle case still does nothing because
// it has no goal object. Targets the derived `isValidToExecute` refuses are
// left alone before the effect runs.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::thing::WEAPON_SET_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{DozerAction, DozerBuildTask, DozerPrimary, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon CarBombWeapon
  PrimaryDamage = 50.0
  PrimaryDamageRadius = 5.0
  AttackRange = 100
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  ClipSize = 1
  AutoReloadsClip = No
End
Locomotor TestLegs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = FOUR_WHEELS
End
Object NoAiTerrorist
  KindOf = INFANTRY
  VisionRange = 111.0
  ShroudClearingRange = 222.0
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ConvertToCarBombCrateCollide ModuleTag_CarBomb
    RequiredKindOf = VEHICLE
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object AiTerrorist
  KindOf = INFANTRY
  VisionRange = 111.0
  ShroudClearingRange = 222.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = ConvertToCarBombCrateCollide ModuleTag_CarBomb
    RequiredKindOf = VEHICLE
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object NoAiHijacker
  KindOf = INFANTRY
  VisionRange = 70.0
  ShroudClearingRange = 80.0
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ConvertToHijackedVehicleCrateCollide ModuleTag_Hijack
    RequiredKindOf = VEHICLE
    ForbiddenKindOf = STRUCTURE
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object CarBombTarget
  KindOf = VEHICLE
  VisionRange = 10.0
  ShroudClearingRange = 20.0
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Weapon = PRIMARY CarBombWeapon
  End
  WeaponSet
    Conditions = CARBOMB
    Weapon = PRIMARY CarBombWeapon
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object HijackDozer
  KindOf = VEHICLE DOZER
  VisionRange = 10.0
  ShroudClearingRange = 20.0
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object InvalidAircraft
  KindOf = VEHICLE AIRCRAFT
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object InvalidBoat
  KindOf = VEHICLE BOAT
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object InvalidDrone
  KindOf = VEHICLE DRONE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object InvalidImmune
  KindOf = VEHICLE IMMUNE_TO_CAPTURE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object InvalidTransport
  KindOf = VEHICLE TRANSPORT
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object EjectTarget
  KindOf = VEHICLE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = EjectPilotDie ModuleTag_Eject
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Rider
  KindOf = INFANTRY
  Geometry = CYLINDER
  GeometryMajorRadius = 2
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player, `Player_1` and `Player_2`, all America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1", "Player_2"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

/// A flat 200 by 200 map, `Player_1` (1) and `Player_2` (2) enemies, and a
/// context whose palette borrows the game data for the closure.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let (human, computer) = (1, 2);
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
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
    // The pathfinder map is not needed by the partition's collision pass,
    // but making it matches a real game's start.
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human, computer);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn car_bomb_bit() -> u32 {
    1 << WEAPON_SET_NAMES
        .iter()
        .position(|&name| name == "CARBOMB")
        .expect("a weapon set")
}

fn module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn task(target: u32) -> DozerBuildTask {
    DozerBuildTask {
        target,
        order_frame: 0,
        dock_start: [0.0; 3],
        dock_action: [0.0; 3],
        dock_end: [0.0; 3],
    }
}

#[test]
fn a_no_ai_terrorist_converts_a_valid_enemy_vehicle_into_a_car_bomb() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let terrorist = spawn(list, ctx, b"NoAiTerrorist", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"CarBombTarget",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        list.objects[terrorist].name = b"BombCar".to_vec();
        list.objects[terrorist].veterancy_level = 2;
        list.objects[terrorist].experience = 10;
        // `Object::setStatus` ORs its mask: the bit goes on, nothing else goes off.
        list.objects[vehicle].status |= status_bit("IS_ATTACKING");
        let terrorist_id = list.objects[terrorist].id;

        partition::update(list, ctx).unwrap();

        assert_eq!(
            list.objects[vehicle].weapon_set_flags & car_bomb_bit(),
            car_bomb_bit()
        );
        assert_eq!(list.objects[vehicle].team, human_team);
        assert_eq!(list.objects[vehicle].name, b"BombCar");
        assert_eq!(list.objects[vehicle].vision_range, 111.0);
        assert_eq!(list.objects[vehicle].shroud_clearing_range, 222.0);
        // `Object::setShroudClearingRange` relooks when the range changes.
        assert_eq!(list.objects[vehicle].sightings.look.how_far, 222.0);
        assert_ne!(list.objects[vehicle].status & status_bit("IS_ATTACKING"), 0);
        assert_ne!(list.objects[vehicle].status & status_bit("IS_CARBOMB"), 0);
        assert_eq!(list.objects[vehicle].veterancy_level, 2);
        // The crate goes through CrateCollide::onCollide's destroy path.
        assert_ne!(list.objects[terrorist].status & status_bit("DESTROYED"), 0);
        destroy::process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.objects[terrorist].id, INVALID_ID);
        assert!(list.find(terrorist_id).is_none());
    });
}

#[test]
fn a_no_ai_hijacker_takes_a_valid_enemy_dozer_and_cancels_its_tasks() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hijacker = spawn(list, ctx, b"NoAiHijacker", human_team, [100.0, 100.0, 0.0]);
        let target = spawn(
            list,
            ctx,
            b"HijackDozer",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        iron_dunes_logic::pathfind::new_map(list, ctx);
        list.objects[hijacker].name = b"StolenRide".to_vec();
        list.objects[hijacker].veterancy_level = 2;
        list.objects[hijacker].experience = 10;
        list.objects[target].veterancy_level = 1;
        list.objects[target].experience = 5;
        // `Object::setStatus` ORs its mask: the bit goes on, nothing else goes off.
        list.objects[target].status |= status_bit("IS_ATTACKING");
        let hijacker_id = list.objects[hijacker].id;
        {
            let ai = module(list, target);
            let ModuleState::Ai(state) = &mut list.objects[target].modules[ai].state else {
                unreachable!("an AI module");
            };
            let dozer = state.dozer.as_mut().expect("a dozer's machine");
            dozer.build_task = Some(task(hijacker_id));
            dozer.repair_task = Some(task(hijacker_id));
            dozer.primary = DozerPrimary::Repair(DozerAction::PickActionPos);
        }

        partition::update(list, ctx).unwrap();

        assert_eq!(list.objects[target].team, human_team);
        assert_ne!(list.objects[target].status & status_bit("HIJACKED"), 0);
        assert_ne!(list.objects[target].status & status_bit("IS_ATTACKING"), 0);
        let ai = module(list, target);
        let ModuleState::Ai(state) = &list.objects[target].modules[ai].state else {
            unreachable!("an AI module");
        };
        let machine = state.machine.as_ref().expect("a state machine");
        // The move to its own position was entered and then idled.
        assert_eq!(machine.state, iron_dunes_logic::module::AiStateId::Idle);
        // The destination is its own position, snapped to its path cell.
        let goal = machine.goal_position;
        assert!((goal[0] - 104.0).abs() < 10.0 && (goal[1] - 100.0).abs() < 10.0);
        assert!(!state.is_moving);
        assert_eq!(
            state.last_command_source,
            iron_dunes_logic::module::CommandSource::Ai
        );
        let dozer = state.dozer.as_ref().expect("a dozer's machine");
        assert_eq!(dozer.build_task, None);
        assert_eq!(dozer.repair_task, None);
        assert_eq!(dozer.primary, DozerPrimary::Idle);
        assert_eq!(list.objects[target].name, b"StolenRide");
        // The greater of the two levels goes on both.
        assert_eq!(list.objects[hijacker].veterancy_level, 2);
        assert_eq!(list.objects[target].veterancy_level, 2);
        // No EjectPilotDie: the hijacker is destroyed and the crate used up.
        assert_ne!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
        destroy::process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.objects[hijacker].id, INVALID_ID);
        assert!(list.find(hijacker_id).is_none());
    });
}

#[test]
fn a_hijack_target_that_can_eject_is_refused_before_any_change() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hijacker = spawn(list, ctx, b"NoAiHijacker", human_team, [100.0, 100.0, 0.0]);
        let target = spawn(
            list,
            ctx,
            b"EjectTarget",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        list.objects[hijacker].name = b"StolenRide".to_vec();
        list.objects[hijacker].veterancy_level = 2;
        list.objects[hijacker].experience = 10;
        list.objects[target].veterancy_level = 1;
        list.objects[target].experience = 5;
        list.objects[target].status |= status_bit("IS_ATTACKING");
        let before = list.objects[target].clone();
        let hijacker_before = list.objects[hijacker].clone();

        let result = partition::update(list, ctx);

        // `HijackerUpdate`'s ride in the vehicle is not ported, so the case is
        // refused before the target is defected, marked, ordered or renamed.
        assert_eq!(result.unwrap_err().kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(list.objects[target].team, before.team);
        assert_eq!(list.objects[target].status, before.status);
        assert_eq!(list.objects[target].name, before.name);
        assert_eq!(list.objects[target].veterancy_level, before.veterancy_level);
        assert_eq!(list.objects[target].experience, before.experience);
        assert_eq!(list.objects[hijacker].name, hijacker_before.name);
        assert_eq!(
            list.objects[hijacker].veterancy_level,
            hijacker_before.veterancy_level
        );
        assert_eq!(
            list.objects[hijacker].experience,
            hijacker_before.experience
        );
        assert_eq!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
    });
}

#[test]
fn invalid_car_bomb_targets_are_refused() {
    for target in [b"InvalidAircraft".as_slice(), b"InvalidBoat"] {
        with_game(|list, ctx, human, computer| {
            let human_team = ctx.players.players[human].default_team.unwrap();
            let computer_team = ctx.players.players[computer].default_team.unwrap();
            let terrorist = spawn(list, ctx, b"NoAiTerrorist", human_team, [100.0, 100.0, 0.0]);
            let vehicle = spawn(list, ctx, target, computer_team, [104.0, 100.0, 0.0]);
            let before = list.objects[vehicle].clone();
            partition::update(list, ctx).unwrap();
            assert_eq!(list.objects[vehicle].team, before.team);
            assert_eq!(list.objects[vehicle].status, before.status);
            assert_eq!(
                list.objects[vehicle].veterancy_level,
                before.veterancy_level
            );
            assert_eq!(list.objects[terrorist].status & status_bit("DESTROYED"), 0);
        });
    }
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let terrorist = spawn(list, ctx, b"NoAiTerrorist", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"CarBombTarget",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        list.objects[vehicle].status |= status_bit("IS_CARBOMB");
        let before = list.objects[vehicle].clone();
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[vehicle].status, before.status);
        assert_eq!(list.objects[vehicle].team, before.team);
        assert_eq!(list.objects[terrorist].status & status_bit("DESTROYED"), 0);
    });
}

#[test]
fn invalid_hijack_targets_are_refused() {
    for target in [
        b"InvalidAircraft".as_slice(),
        b"InvalidBoat",
        b"InvalidDrone",
        b"InvalidImmune",
    ] {
        with_game(|list, ctx, human, computer| {
            let human_team = ctx.players.players[human].default_team.unwrap();
            let computer_team = ctx.players.players[computer].default_team.unwrap();
            let hijacker = spawn(list, ctx, b"NoAiHijacker", human_team, [100.0, 100.0, 0.0]);
            let vehicle = spawn(list, ctx, target, computer_team, [104.0, 100.0, 0.0]);
            let before = list.objects[vehicle].clone();
            partition::update(list, ctx).unwrap();
            assert_eq!(list.objects[vehicle].team, before.team);
            assert_eq!(list.objects[vehicle].status, before.status);
            assert_eq!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
        });
    }
    // Already hijacked.
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hijacker = spawn(list, ctx, b"NoAiHijacker", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"HijackDozer",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        list.objects[vehicle].status |= status_bit("HIJACKED");
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[vehicle].team, computer_team);
        assert_eq!(list.objects[vehicle].name, Vec::<u8>::new());
        assert_eq!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
    });
    // A transport with a rider in it.
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hijacker = spawn(list, ctx, b"NoAiHijacker", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"InvalidTransport",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Rider", computer_team, [0.0, 0.0, 0.0]);
        let contain = list.objects[vehicle]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Transport(_)))
            .expect("a transport");
        let ModuleState::Transport(contain) = &mut list.objects[vehicle].modules[contain].state
        else {
            unreachable!("a transport");
        };
        contain.contained.push(rider);
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[vehicle].team, computer_team);
        assert_eq!(list.objects[vehicle].name, Vec::<u8>::new());
        assert_eq!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
    });
    // An ally is not an enemy.
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let hijacker = spawn(list, ctx, b"NoAiHijacker", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(list, ctx, b"HijackDozer", human_team, [104.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[vehicle].team, human_team);
        assert_eq!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
    });
}

#[test]
fn an_ai_terrorist_with_another_goal_leaves_the_vehicle_alone() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let terrorist = spawn(list, ctx, b"AiTerrorist", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"CarBombTarget",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        let before = list.objects[vehicle].clone();
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[vehicle].team, before.team);
        assert_eq!(list.objects[vehicle].status, before.status);
        assert_eq!(list.objects[vehicle].name, before.name);
        assert_eq!(
            list.objects[vehicle].veterancy_level,
            before.veterancy_level
        );
        assert_eq!(list.objects[terrorist].status & status_bit("DESTROYED"), 0);
    });
}

#[test]
fn an_ai_terrorist_going_for_the_vehicle_converts_it() {
    use iron_dunes_logic::ai::moving::ai_enter;
    use iron_dunes_logic::module::CommandSource;

    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let terrorist = spawn(list, ctx, b"AiTerrorist", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"CarBombTarget",
            computer_team,
            [160.0, 100.0, 0.0],
        );
        iron_dunes_logic::pathfind::new_map(list, ctx);
        let ai = module(list, terrorist);
        ai_enter(list, ctx, terrorist, ai, vehicle, CommandSource::Script).unwrap();
        set_position(list, ctx, vehicle, [104.0, 100.0, 0.0]).unwrap();

        partition::update(list, ctx).unwrap();

        assert_eq!(list.objects[vehicle].team, human_team);
        assert_ne!(list.objects[vehicle].status & status_bit("IS_CARBOMB"), 0);
        assert_ne!(list.objects[terrorist].status & status_bit("DESTROYED"), 0);
    });
}
