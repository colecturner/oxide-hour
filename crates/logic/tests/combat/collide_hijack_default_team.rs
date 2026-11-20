// The hijack and car bomb crates and the unit crate where the original
// reads a null `AIUpdateInterface` or `Player::getDefaultTeam`:
// `ConvertToHijackedVehicleCrateCollide::executeCrateBehavior` assumes the
// target has an AI, except that `CrateCollide::isValidToExecute` lets a
// building pickup through without one, and the original's default team is
// null for a player whose `team<name>` was never made. The port skips the
// AI-only orders and stands a null team in as the neutral player's default
// team, as `Object`'s constructor does for a null creation team, then runs
// the rest of the original's effects in order; `UnitCrateCollide` likewise
// hands its null team to `newObject`, which puts the units on that neutral
// team.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::{install_logic_rng_log, take_logic_rng_log, Random};
use iron_dunes_data::thing::WEAPON_SET_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io::Write;
use std::sync::{Arc, Mutex};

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
Object Hijacker
  KindOf = INFANTRY
  VisionRange = 111.0
  ShroudClearingRange = 222.0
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
Object BuildingHijacker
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
    BuildingPickup = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object HijackTarget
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
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object HijackDozer
  KindOf = DOZER VEHICLE
  VisionRange = 10.0
  ShroudClearingRange = 20.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    BoredTime = 100000
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object NoAiBuilding
  KindOf = STRUCTURE
  VisionRange = 10.0
  ShroudClearingRange = 20.0
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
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
Object Terrorist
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
Object UnitPicker
  KindOf = VEHICLE
  VisionRange = 10.0
  ShroudClearingRange = 20.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object UnitCrate
  KindOf = CRATE
  Behavior = UnitCrateCollide ModuleTag_Crate
    ForbiddenKindOf = PROJECTILE
    UnitCount = 2
    UnitName = Crusader
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Crusader
  KindOf = VEHICLE
  IsTrainable = Yes
  ExperienceRequired = 0 5 10 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|module| matches!(module.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn car_bomb_bit() -> u32 {
    1 << WEAPON_SET_NAMES
        .iter()
        .position(|&name| name == "CARBOMB")
        .expect("a weapon set")
}

#[test]
fn a_hijack_target_without_an_ai_is_converted_without_ai_orders() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hijacker = spawn(
            list,
            ctx,
            b"BuildingHijacker",
            human_team,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(
            list,
            ctx,
            b"NoAiBuilding",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        list.objects[hijacker].name = b"StolenRide".to_vec();
        list.objects[hijacker].veterancy_level = 2;
        list.objects[hijacker].experience = 10;
        list.objects[target].veterancy_level = 1;
        list.objects[target].experience = 5;
        let hijacker_id = list.objects[hijacker].id;

        partition::update(list, ctx).unwrap();

        // The original's `targetAI` calls are the only part that needs an AI;
        // the team switch, status, name and veterancy do not.
        assert!(!list.objects[target]
            .modules
            .iter()
            .any(|module| matches!(module.state, ModuleState::Ai(_))));
        assert_eq!(list.objects[target].team, human_team);
        assert_ne!(list.objects[target].status & status_bit("HIJACKED"), 0);
        assert_eq!(list.objects[target].name, b"StolenRide");
        assert_eq!(list.objects[target].veterancy_level, 2);
        assert_eq!(list.objects[hijacker].veterancy_level, 2);
        assert_ne!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
        destroy::process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.objects[hijacker].id, INVALID_ID);
        assert!(list.find(hijacker_id).is_none());
    });
}

#[test]
fn a_hijack_without_a_default_team_converts_to_the_neutral_team() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let neutral_team = ctx.players.players[0]
            .default_team
            .expect("the neutral player's default team");
        let hijacker = spawn(list, ctx, b"Hijacker", human_team, [100.0, 100.0, 0.0]);
        let target = spawn(
            list,
            ctx,
            b"HijackTarget",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        list.objects[hijacker].name = b"StolenRide".to_vec();
        list.objects[hijacker].veterancy_level = 2;
        list.objects[hijacker].experience = 10;
        list.objects[target].veterancy_level = 1;
        list.objects[target].experience = 5;
        assert_ne!(neutral_team, computer_team);
        // `Player::getDefaultTeam` is null: the port's stand-in is the
        // neutral player's default team, as `Object`'s constructor uses for
        // a null creation team.
        ctx.players.players[human].default_team = None;
        let hijacker_id = list.objects[hijacker].id;

        partition::update(list, ctx).unwrap();

        assert_eq!(list.objects[target].team, neutral_team);
        assert_ne!(list.objects[target].status & status_bit("HIJACKED"), 0);
        assert_eq!(list.objects[target].name, b"StolenRide");
        assert_eq!(list.objects[target].veterancy_level, 2);
        assert_eq!(list.objects[hijacker].veterancy_level, 2);
        // The target's own AI still moves to its position and then idles,
        // from the AI source, on the neutral stand-in team.
        let ai = ai_module(list, target);
        let ModuleState::Ai(state) = &list.objects[target].modules[ai].state else {
            unreachable!("an AI module");
        };
        let machine = state.machine.as_ref().expect("a state machine");
        assert_eq!(machine.state, iron_dunes_logic::module::AiStateId::Idle);
        assert_eq!(state.last_command_source, CommandSource::Ai);
        assert_ne!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
        destroy::process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.objects[hijacker].id, INVALID_ID);
        assert!(list.find(hijacker_id).is_none());
    });
}

#[test]
fn a_car_bomb_without_a_default_team_converts_to_the_neutral_team() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let neutral_team = ctx.players.players[0]
            .default_team
            .expect("the neutral player's default team");
        let terrorist = spawn(list, ctx, b"Terrorist", human_team, [100.0, 100.0, 0.0]);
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
        assert_ne!(neutral_team, computer_team);
        // `getDefaultTeam` is null; `defect` moves the target to the neutral
        // stand-in team and the rest of the conversion runs.
        ctx.players.players[human].default_team = None;
        let terrorist_id = list.objects[terrorist].id;

        partition::update(list, ctx).unwrap();

        assert_eq!(list.objects[vehicle].team, neutral_team);
        assert_eq!(
            list.objects[vehicle].weapon_set_flags & car_bomb_bit(),
            car_bomb_bit()
        );
        assert_eq!(list.objects[vehicle].name, b"BombCar");
        assert_eq!(list.objects[vehicle].vision_range, 111.0);
        assert_eq!(list.objects[vehicle].shroud_clearing_range, 222.0);
        assert_ne!(list.objects[vehicle].status & status_bit("IS_CARBOMB"), 0);
        assert_eq!(list.objects[vehicle].veterancy_level, 2);
        assert_ne!(list.objects[terrorist].status & status_bit("DESTROYED"), 0);
        destroy::process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.objects[terrorist].id, INVALID_ID);
        assert!(list.find(terrorist_id).is_none());
    });
}

#[test]
fn a_unit_crate_without_a_default_team_makes_units_on_the_neutral_team() {
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let neutral_team = ctx.players.players[0]
            .default_team
            .expect("the neutral player's default team");
        let picker = spawn(list, ctx, b"UnitPicker", human_team, [100.0, 100.0, 0.0]);
        list.objects[picker].orientation = 0.5;
        // The crate's own team is neither the picker's player's default team
        // (which is null below) nor the neutral team, so passing the crate's
        // team instead of the picker's would fail the assertions.
        assert_ne!(human_team, neutral_team);
        let crate_object = spawn(list, ctx, b"UnitCrate", human_team, [104.0, 100.0, 0.0]);
        let crusader = ctx.things.find_index(b"Crusader").unwrap();
        // The picker's player has no default team; `newObject` receives the
        // null team and makes each unit on the neutral player's default team.
        ctx.players.players[human].default_team = None;

        partition::update(list, ctx).unwrap();

        assert_ne!(
            list.objects[crate_object].status & status_bit("DESTROYED"),
            0
        );
        let made: Vec<_> = list
            .objects
            .iter()
            .filter(|object| object.template == crusader)
            .collect();
        assert_eq!(made.len(), 2);
        let picker_position = list.objects[picker].position;
        for object in made {
            assert_eq!(object.team, neutral_team);
            let dx = object.position[0] - picker_position[0];
            let dy = object.position[1] - picker_position[1];
            assert!(dx * dx + dy * dy <= 20.0 * 20.0 + 1e-3);
            assert_eq!(object.orientation, list.objects[picker].orientation);
        }
    });
}

struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// `executeCrateBehavior` cancels each of the dozer's three tasks
/// (`for (task = DOZER_TASK_FIRST; task < DOZER_NUM_TASKS; ++task)
/// dozerAI->cancelTask(task)`), none of them pending here, and every
/// `internalCancelTask` ends with `aiIdle(CMD_FROM_AI)`. With the capture's
/// own idle (`Object::onCapture`) and the hijack's `aiIdle`, the dozer
/// enters the idle state five times, each drawing its sleep offset. In
/// 15-07-24 frame 21462 a hijacked Dozer drew five of them in retail.
#[test]
fn a_hijacked_dozer_idles_once_for_each_of_its_three_cancelled_tasks() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        spawn(list, ctx, b"Hijacker", human_team, [100.0, 100.0, 0.0]);
        let dozer = spawn(
            list,
            ctx,
            b"HijackDozer",
            computer_team,
            [104.0, 100.0, 0.0],
        );

        let buffer = Arc::new(Mutex::new(Vec::new()));
        install_logic_rng_log(Sink(buffer.clone()));
        partition::update(list, ctx).unwrap();
        take_logic_rng_log();
        let text = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
        let idles = text
            .lines()
            .filter(|line| line.contains("crates/logic/src/ai_player.rs line"))
            .count();

        assert_eq!(list.objects[dozer].team, human_team);
        assert_eq!(idles, 5, "the dozer's idle draws:\n{text}");
    });
}
