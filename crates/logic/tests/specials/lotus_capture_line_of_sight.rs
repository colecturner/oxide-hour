// `SpecialAbilityUpdate::isWithinStartAbilityRange` with `ApproachRequiresLOS`:
// `PartitionFilterLineOfSight` checks the terrain from eye to eye, but its
// obstacle test (`isAttackViewBlockedByObstacle`) blocks nothing for a unit
// that is not `ATTACK_NEEDS_LINE_OF_SIGHT` (`reference/ea-AIPathfind.cpp:9393-9404`).
// The target must also be among the objects `iterateObjectsInRange` finds,
// whose partition search looks only in the cells within the range's cell
// distance (`reference/ea-SpecialAbilityUpdate.cpp:877-890`,
// `PartitionManager::getClosestObjects`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind::{self, add_object_to_pathfind_map};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_ability::SpecialAbility;
use oxide_hour_logic::special_power::do_special_power_at_object;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
SpecialPower CaptureBuilding
  Enum = SPECIAL_BLACKLOTUS_CAPTURE_BUILDING
  ReloadTime = 1000
End
Object EnemyBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object RoundBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 30
  GeometryHeight = 20
End
Object DataStream
  KindOf = IMMOBILE
End
Object Lotus
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = CaptureBuilding
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = CaptureBuilding
    StartAbilityRange = 150
    PreparationTime = 150
    NeedToFaceTarget = No
    ApproachRequiresLOS = Yes
    SpecialObject = DataStream
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object SightedLotus
  KindOf = INFANTRY ATTACK_NEEDS_LINE_OF_SIGHT
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = CaptureBuilding
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = CaptureBuilding
    StartAbilityRange = 150
    PreparationTime = 150
    NeedToFaceTarget = No
    ApproachRequiresLOS = Yes
    SpecialObject = DataStream
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A three-player game on flat terrain with no build lists or map objects.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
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
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn module_of(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
        .expect("a SpecialAbilityUpdate")
}

fn ability(list: &ObjectList, object: usize) -> &SpecialAbility {
    let ModuleState::SpecialAbility(state) =
        &list.objects[object].modules[module_of(list, object)].state
    else {
        unreachable!("a SpecialAbilityUpdate")
    };
    state
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

/// A building between the Lotus and its target, on the pathfinder's map.
fn wall_between(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let wall = spawn(list, ctx, b"EnemyBuilding", team, [265.0, 200.0, 0.0]);
    add_object_to_pathfind_map(list, ctx, wall);
    wall
}

#[test]
fn a_building_in_the_way_does_not_hide_the_target_from_a_lotus() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        wall_between(list, ctx, computer_team);
        let building = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [330.0, 200.0, 0.0],
        );
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", building).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        // In range and in sight over flat ground: preparation starts at once,
        // where the obstacle test would have sent it walking.
        assert!(ability(list, lotus).within_start_ability_range);
        assert_eq!(ability(list, lotus).prep_frames, 5);
    });
}

#[test]
fn a_building_in_the_way_hides_the_target_from_a_unit_that_needs_line_of_sight() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lotus = spawn(list, ctx, b"SightedLotus", human_team, [200.0, 200.0, 0.0]);
        wall_between(list, ctx, computer_team);
        let building = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [330.0, 200.0, 0.0],
        );
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", building).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(ability(list, lotus).active);
        assert!(!ability(list, lotus).within_start_ability_range);
        assert_eq!(ability(list, lotus).prep_frames, 0);
    });
}

/// 146 between the bounding circles is within the 147.5 the line-of-sight
/// search uses (150 less a quarter cell), but the building's cell lies
/// beyond the cells that search covers, so the Lotus is not yet in range.
/// In a crafted Flooded Plains replay a Missile Defender started its laser
/// a frame early when only the distance was compared.
#[test]
fn a_target_beyond_the_searched_cells_is_not_yet_in_range() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lotus = spawn(list, ctx, b"Lotus", human_team, [205.0, 205.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"RoundBuilding",
            computer_team,
            [385.0, 205.0, 0.0],
        );
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", building).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(ability(list, lotus).active);
        assert!(!ability(list, lotus).within_start_ability_range);
        assert_eq!(ability(list, lotus).prep_frames, 0);
    });
}
