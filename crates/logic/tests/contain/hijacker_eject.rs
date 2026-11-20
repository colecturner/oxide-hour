// `ConvertToHijackedVehicleCrateCollide::executeCrateBehavior`'s ejection
// branch and `HijackerUpdate::update`, from the pinned
// reference/ea-ConvertToHijackedVehicleCrateCollide.cpp and
// reference/ea-HijackerUpdate.cpp: a hijacker whose target has an
// `EjectPilotDie` rides hidden and out of the partition manager, follows the
// target's position and shares the greater veterancy level, then rejoins the
// world when the target is gone, dropping into its parachute when the target
// was significantly above the terrain.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::destroy;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = ConvertToHijackedVehicleCrateCollide ModuleTag_Hijack
    RequiredKindOf = VEHICLE
    ForbiddenKindOf = STRUCTURE
  End
  Behavior = HijackerUpdate ModuleTag_HijackUpdate
    ParachuteName = Chute
  End
  Locomotor = SET_NORMAL TestLegs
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
  Behavior = EjectPilotDie ModuleTag_Eject
  End
  Behavior = DestroyDie ModuleTag_Destroy
  End
  Locomotor = SET_NORMAL TestLegs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object HoveringTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = EjectPilotDie ModuleTag_Eject
  End
  Behavior = DestroyDie ModuleTag_Destroy
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Chute
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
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

/// A flat 200 by 200 map, `Player_1` (1) and `Player_2` (2) enemies.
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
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
    oxide_hour_logic::pathfind::ai_module(list, object).expect("an AI module")
}

fn set_ai_goal(list: &mut ObjectList, object: usize, goal: u32) {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        panic!("an AI module");
    };
    ai.machine.as_mut().expect("an AI machine").goal_object = goal;
}

/// One frame: `HijackerUpdate` updates every frame through the frame loop.
fn ride(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

fn name_index(names: &[&str], name: &str) -> usize {
    names.iter().position(|&n| n == name).expect("a name")
}

fn kill_vehicle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    vehicle: usize,
    source: usize,
) {
    let info = DamageInfo {
        damage_type: name_index(&DAMAGE_TYPE_NAMES, "UNRESISTABLE"),
        death_type: name_index(&DEATH_NAMES, "NORMAL"),
        source: Some(source),
        amount: 1000.0,
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, vehicle, &info).unwrap();
    destroy::process_destroy_list(list, ctx).unwrap();
}

const HIDDEN_BITS: [&str; 3] = ["NO_COLLISIONS", "MASKED", "UNSELECTABLE"];

fn assert_hidden(list: &ObjectList, hijacker: usize) {
    for bit in HIDDEN_BITS {
        assert_ne!(
            list.objects[hijacker].status & status_bit(bit),
            0,
            "{bit} is set while riding"
        );
    }
    assert!(
        list.partition.data[hijacker].is_none(),
        "the hijacker is out of the partition manager"
    );
}

fn assert_visible(list: &ObjectList, hijacker: usize) {
    for bit in HIDDEN_BITS {
        assert_eq!(
            list.objects[hijacker].status & status_bit(bit),
            0,
            "{bit} is cleared after ejection"
        );
    }
    assert!(
        list.partition.data[hijacker].is_some(),
        "the hijacker is back in the partition manager"
    );
}

/// After ejection into a chute, the ride's mask is gone. The chute's
/// `addToContain` sets `UNSELECTABLE` again (`Object::onContainedBy`), and
/// its update gives the falling rider `NO_COLLISIONS`
/// (reference/ea-ParachuteContain.cpp:366), within the same frame.
fn assert_not_hidden(list: &ObjectList, hijacker: usize) {
    assert_eq!(
        list.objects[hijacker].status & status_bit("MASKED"),
        0,
        "MASKED is cleared after ejection"
    );
    assert!(
        list.partition.data[hijacker].is_some(),
        "the hijacker is back in the partition manager"
    );
}

#[test]
fn a_hijacker_rides_hidden_and_follows_its_vehicle() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hijacker = spawn(list, ctx, b"Hijacker", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"HijackTarget",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        list.objects[hijacker].name = b"StolenRide".to_vec();
        list.objects[hijacker].veterancy_level = 1;
        list.objects[hijacker].experience = 5;
        list.objects[vehicle].veterancy_level = 1;
        list.objects[vehicle].experience = 5;
        let vehicle_id = list.objects[vehicle].id;
        set_ai_goal(list, hijacker, vehicle_id);

        // The collide dispatch in the frame's partition update:
        // `ConvertToHijackedVehicleCrateCollide` executes because the target
        // has an `EjectPilotDie`.
        ride(list, ctx);

        assert_eq!(list.objects[vehicle].team, human_team);
        assert_ne!(list.objects[vehicle].status & status_bit("HIJACKED"), 0);
        assert_eq!(list.objects[vehicle].name, b"StolenRide");
        // The ride takes the hijacker's vision and shroud range.
        assert_eq!(list.objects[vehicle].vision_range, 111.0);
        assert_eq!(list.objects[vehicle].shroud_clearing_range, 222.0);
        // The hijacker is alive and rides hidden; the crate is not used up.
        assert_eq!(list.objects[hijacker].status & status_bit("DESTROYED"), 0);
        assert_hidden(list, hijacker);
        let ai = ai_module(list, hijacker);
        let ModuleState::Ai(state) = &list.objects[hijacker].modules[ai].state else {
            unreachable!("an AI module");
        };
        assert_eq!(
            state.machine.as_ref().expect("a machine").state,
            oxide_hour_logic::module::AiStateId::Idle
        );
        assert_eq!(state.last_command_source, CommandSource::Ai);

        // The target moves (its own AI then settles it on its pathfinding
        // cell's center); the ride follows it and shares the greater
        // veterancy level, which the update re-reads each frame.
        set_position(list, ctx, vehicle, [140.0, 120.0, 0.0]).unwrap();
        list.objects[vehicle].veterancy_level = 2;
        list.objects[vehicle].experience = 10;
        ride(list, ctx);
        assert_eq!(
            list.objects[hijacker].position,
            list.objects[vehicle].position
        );
        assert_eq!(list.objects[hijacker].veterancy_level, 2);
        assert_eq!(list.objects[vehicle].veterancy_level, 2);
        assert_eq!(list.objects[hijacker].experience, 10);
        assert_eq!(list.objects[vehicle].experience, 10);
        assert_hidden(list, hijacker);

        // The vehicle dies: the hijacker rejoins the world at the last
        // position, visible and colliding again, with its AI idle.
        let last = list.objects[vehicle].position;
        kill_vehicle(list, ctx, vehicle, hijacker);
        assert_eq!(list.objects[hijacker].position, last);
        ride(list, ctx);
        assert_eq!(list.objects[hijacker].position, last);
        assert_visible(list, hijacker);
        assert_eq!(list.objects[hijacker].contained_by, None);
        let ai = ai_module(list, hijacker);
        let ModuleState::Ai(state) = &list.objects[hijacker].modules[ai].state else {
            unreachable!("an AI module");
        };
        assert_eq!(
            state.machine.as_ref().expect("a machine").state,
            oxide_hour_logic::module::AiStateId::Idle
        );
        assert_eq!(state.last_command_source, CommandSource::Ai);
        // No chute was made: the target was on the ground.
        assert!(!list.objects.iter().any(|object| object.id != INVALID_ID
            && object.template == ctx.things.find_index(b"Chute").unwrap()));
    });
}

#[test]
fn an_airborne_vehicle_ejects_the_hijacker_into_the_parachute() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hijacker = spawn(list, ctx, b"Hijacker", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"HoveringTarget",
            computer_team,
            [104.0, 100.0, 0.0],
        );
        set_ai_goal(list, hijacker, list.objects[vehicle].id);
        ride(list, ctx);
        assert_hidden(list, hijacker);

        // The last ride update samples the target above the terrain and
        // records its position for the ejection.
        set_position(list, ctx, vehicle, [120.0, 80.0, 500.0]).unwrap();
        ride(list, ctx);
        assert_eq!(list.objects[vehicle].position, [120.0, 80.0, 500.0]);
        assert_eq!(list.objects[hijacker].position, [120.0, 80.0, 500.0]);

        kill_vehicle(list, ctx, vehicle, hijacker);
        ride(list, ctx);
        assert_not_hidden(list, hijacker);
        let chute_template = ctx.things.find_index(b"Chute").unwrap();
        let chute = list
            .objects
            .iter()
            .position(|object| object.id != INVALID_ID && object.template == chute_template)
            .expect("a parachute");
        assert_eq!(list.objects[chute].position, [120.0, 80.0, 500.0]);
        assert_eq!(list.objects[hijacker].contained_by, Some(chute));
        assert_ne!(list.objects[hijacker].status & status_bit("PARACHUTING"), 0);
        // The chute is the hijacker's last ride's team.
        assert_eq!(list.objects[chute].team, human_team);
    });
}
