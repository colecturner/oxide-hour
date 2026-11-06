// `SKIRMISH_FIRE_SPECIAL_POWER_AT_MOST_COST`: EA
// `ScriptActions::doSkirmishFireSpecialPowerAtMostCost`,
// `AIPlayer::computeSuperweaponTarget`, `AIPlayer::getPlayerSuperweaponValue`
// and the `AISkirmishPlayer` cluster-mines override. These tests use real
// INI, map waypoints, the object factory and the special-power module entry
// points.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::special_power::fire_special_power_at_most_cost;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower TestPower
  Enum = SPECIAL_PARTICLE_UPLINK_CANNON
  ReloadTime = 0
End
SpecialPower SlowPower
  Enum = SPECIAL_PARTICLE_UPLINK_CANNON
  ReloadTime = 100
End
SpecialPower SharedPower
  Enum = SPECIAL_PARTICLE_UPLINK_CANNON
  SharedSyncedTimer = Yes
  ReloadTime = 100
End
SpecialPower SneakPower
  Enum = SPECIAL_SNEAK_ATTACK
  ReloadTime = 0
End
SpecialPower SneakNoAdjustPower
  Enum = SPECIAL_SNEAK_ATTACK
  ReloadTime = 0
End
SpecialPower ClusterPower
  Enum = SPECIAL_CLUSTER_MINES
  ReloadTime = 0
End
ObjectCreationList TestOcl
  CreateObject
    ObjectNames = TargetMarker
  End
End
Object TargetMarker
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object TestLauncher
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = TestPower
    OCL = TestOcl
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SlowLauncher
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SlowPower
    OCL = TestOcl
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SharedLauncher
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SharedPower
    OCL = TestOcl
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SneakLauncher
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SneakPower
    OCL = TestOcl
    CreateLocation = CREATE_AT_LOCATION
    ReferenceObject = TestStructure
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SneakNoAdjustLauncher
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SneakNoAdjustPower
    OCL = TestOcl
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ClusterLauncher
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = ClusterPower
    OCL = TestOcl
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TestStructure
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 1000
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object CheapStructure
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyDefense
  KindOf = STRUCTURE IMMOBILE FS_BASE_DEFENSE
  BuildCost = 1000
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyVehicle
  KindOf = VEHICLE
  BuildCost = 1000
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// A four-player game; `Player_1` is the action's player and `Player_2` its
/// usual enemy, with `Player_3` there for the tests that need a second one.
/// The neutral player is index 0.
fn with_game<F>(waypoints: Vec<Waypoint>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [
        ("", false),
        ("Player_1", false),
        ("Player_2", false),
        ("Player_3", false),
    ] {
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
    // A skirmish game's players are computers; `newGame` otherwise makes the
    // first named side human.
    for player in 1..players.player_count {
        players.players[player].set_player_type(PlayerType::Computer, true, false);
    }
    let mut random = Random::new(1);
    let side_scripts: Vec<Option<&iron_dunes_map::script::ScriptList>> =
        vec![None; players.player_count];
    let scripts = script_engine::new_map(&teams, &mut keys, &mut random, &side_scripts);

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![0; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.scripts = Some(scripts);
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
    f(&mut list, &mut ctx, 1, 2);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let team = ctx.players.players[player]
        .default_team
        .expect("a default team");
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn fire(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    power: &[u8],
) -> std::io::Result<()> {
    fire_special_power_at_most_cost(list, ctx, player, power)
}

fn last_created(list: &ObjectList) -> usize {
    list.objects.len() - 1
}

fn waypoint(id: u32, path_label: &[u8], x: f32, y: f32) -> Waypoint {
    Waypoint {
        id,
        name: Vec::new(),
        location: [x, y, 0.0],
        path_labels: [path_label.to_vec(), Vec::new(), Vec::new()],
        bi_directional: false,
        links: Vec::new(),
    }
}

/// A random stream whose next draw is the wanted `GameLogicRandomValue`.
fn random_whose_next_is(wanted: i32, low: i32, high: i32) -> Random {
    let mut random = Random::new(1);
    loop {
        let mut next = random.clone();
        if next.inclusive_i32(low, high) == wanted {
            return random;
        }
        random = next;
    }
}

#[test]
fn a_ready_power_fires_at_the_most_valuable_enemy_structure() {
    with_game(Vec::new(), |list, ctx, player, enemy| {
        ctx.frame = 100;
        ctx.players.players[player].current_enemy = Some(enemy);
        spawn(list, ctx, player, b"TestLauncher", [20.0, 20.0, 0.0]);
        // Two cheap structures bound the enemy base, with the 1000-cost
        // structure exactly between them.
        spawn(list, ctx, enemy, b"CheapStructure", [0.0, 0.0, 0.0]);
        spawn(list, ctx, enemy, b"TestStructure", [100.0, 0.0, 0.0]);
        spawn(list, ctx, enemy, b"CheapStructure", [200.0, 0.0, 0.0]);
        let before = list.objects.len();

        fire(list, ctx, player, b"TestPower").unwrap();

        assert_eq!(list.objects.len(), before + 1);
        // `REAL_TO_INT_CEIL`'s fast ceiling gives four columns; every
        // iteration direction samples the middle column, which is the
        // high-cost structure's exact center, and the fine grid keeps it.
        assert_eq!(list.objects[last_created(list)].position, [100.0, 0.0, 0.0]);
    });
}

#[test]
fn a_missing_enemy_power_module_or_player_is_a_no_op() {
    with_game(Vec::new(), |list, ctx, player, enemy| {
        ctx.frame = 0;
        spawn(list, ctx, player, b"SlowLauncher", [20.0, 20.0, 0.0]);

        // No enemy player has objects and there is no human, so the skirmish
        // AI's five-second check finds no one to acquire.
        ctx.players.players[player].current_enemy = None;
        let before = list.objects.len();
        fire(list, ctx, player, b"SlowPower").unwrap();
        assert_eq!(list.objects.len(), before);

        spawn(list, ctx, enemy, b"TestStructure", [100.0, 100.0, 0.0]);
        let before = list.objects.len();
        ctx.players.players[player].current_enemy = Some(enemy);
        // No template of that name.
        fire(list, ctx, player, b"MissingPower").unwrap();
        assert_eq!(list.objects.len(), before);

        // The module exists but is not ready until frame 100.
        fire(list, ctx, player, b"SlowPower").unwrap();
        assert_eq!(list.objects.len(), before);

        // A player index outside the list is the null player.
        fire(list, ctx, ctx.players.players.len(), b"SlowPower").unwrap();
        assert_eq!(list.objects.len(), before);
    });
}

#[test]
fn a_stale_enemy_is_reacquired_before_the_target_search() {
    with_game(Vec::new(), |list, ctx, player, enemy| {
        let stale = 3;
        ctx.frame = 100;
        ctx.players.players[player].current_enemy = Some(stale);
        ctx.players.players[player].set_player_relationship(enemy, Relationship::Enemies);
        ctx.players.players[player]
            .ai
            .as_mut()
            .expect("a skirmish AI")
            .frame_to_check_enemy = 0;
        spawn(list, ctx, player, b"TestLauncher", [20.0, 20.0, 0.0]);
        // The stale enemy has no objects; only `enemy` is a candidate.
        spawn(list, ctx, enemy, b"TestStructure", [300.0, 300.0, 0.0]);
        let before = list.objects.len();

        fire(list, ctx, player, b"TestPower").unwrap();

        // `getAiEnemy` acquired the only player with objects.
        assert_eq!(ctx.players.players[player].current_enemy, Some(enemy));
        assert_eq!(list.objects.len(), before + 1);
        assert_eq!(
            list.objects[last_created(list)].position,
            [300.0, 300.0, 0.0]
        );
    });
}

#[test]
fn the_enemy_is_the_script_current_players_enemy() {
    with_game(Vec::new(), |list, ctx, player, named_enemy| {
        let current = named_enemy;
        let target = 3;
        ctx.frame = 100;
        // Keep both cached enemies until the action asks for one.
        for candidate in [player, current] {
            ctx.players.players[candidate]
                .ai
                .as_mut()
                .expect("a skirmish AI")
                .frame_to_check_enemy = ctx.frame + 5 * 300;
        }
        // The action names `player`, whose enemy is Player_2, but the
        // script's current player is Player_2, whose enemy is Player_3.
        ctx.players.players[player].current_enemy = Some(named_enemy);
        ctx.players.players[current].current_enemy = Some(target);
        list.scripts
            .as_mut()
            .expect("the script engine")
            .current_player = Some(current);
        spawn(list, ctx, player, b"TestLauncher", [20.0, 20.0, 0.0]);
        spawn(
            list,
            ctx,
            named_enemy,
            b"TestStructure",
            [600.0, 600.0, 0.0],
        );
        spawn(list, ctx, target, b"TestStructure", [300.0, 300.0, 0.0]);
        let before = list.objects.len();

        fire(list, ctx, player, b"TestPower").unwrap();

        assert_eq!(list.objects.len(), before + 1);
        assert_eq!(
            list.objects[last_created(list)].position,
            [300.0, 300.0, 0.0]
        );
    });
}

#[test]
fn a_shared_timer_stops_a_second_shot_in_the_same_frame() {
    with_game(Vec::new(), |list, ctx, player, enemy| {
        ctx.frame = 10;
        ctx.players.players[player].current_enemy = Some(enemy);
        spawn(list, ctx, player, b"SharedLauncher", [20.0, 20.0, 0.0]);
        spawn(list, ctx, enemy, b"TestStructure", [100.0, 100.0, 0.0]);
        let before = list.objects.len();

        fire(list, ctx, player, b"SharedPower").unwrap();
        assert_eq!(list.objects.len(), before + 1);
        assert_eq!(
            list.objects[last_created(list)].position,
            [100.0, 100.0, 0.0]
        );
        let after_first = list.objects.len();

        // The first shot reset the player's shared ready frame to now + 100.
        fire(list, ctx, player, b"SharedPower").unwrap();
        assert_eq!(list.objects.len(), after_first);
    });
}

#[test]
fn sneak_attack_adjusts_an_occupied_target_to_a_construction_zone() {
    with_game(Vec::new(), |list, ctx, player, enemy| {
        ctx.frame = 100;
        // A campaign AI has no `getAiEnemy`, so the script's enemy falls back
        // to the first human. The generic target path also keeps the
        // placement wiggle free of the skirmish build margin.
        if let Some(ai) = &mut ctx.players.players[player].ai {
            ai.kind = iron_dunes_logic::player::AiKind::Campaign;
        }
        ctx.players.players[enemy].set_player_type(PlayerType::Human, false, false);
        spawn(list, ctx, player, b"SneakLauncher", [20.0, 20.0, 0.0]);
        spawn(list, ctx, enemy, b"TestStructure", [300.0, 300.0, 0.0]);
        // The build-nearness check reads the partition's object cells.
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        let before = list.objects.len();

        fire(list, ctx, player, b"SneakPower").unwrap();

        // The raw target is the structure's center. The first legal square
        // in `calcClosestConstructionZoneLocation`'s wiggle is 30 units
        // closer to the origin on each axis.
        assert_eq!(list.objects.len(), before + 1);
        assert_eq!(
            list.objects[last_created(list)].position,
            [270.0, 270.0, 0.0]
        );
    });
}

#[test]
fn sneak_attack_treats_defenses_and_units_as_negative_value() {
    with_game(Vec::new(), |list, ctx, player, enemy| {
        ctx.frame = 100;
        ctx.players.players[player].current_enemy = Some(enemy);
        spawn(list, ctx, player, b"TestLauncher", [20.0, 20.0, 0.0]);
        spawn(
            list,
            ctx,
            player,
            b"SneakNoAdjustLauncher",
            [40.0, 20.0, 0.0],
        );
        // All three sit at the same point, so the coarse grid has one cell.
        spawn(list, ctx, enemy, b"CheapStructure", [300.0, 300.0, 0.0]);
        spawn(list, ctx, enemy, b"EnemyDefense", [300.0, 300.0, 0.0]);
        spawn(list, ctx, enemy, b"EnemyVehicle", [300.0, 300.0, 0.0]);
        let before = list.objects.len();

        // A non-sneak power values the defense and vehicle positively.
        fire(list, ctx, player, b"TestPower").unwrap();
        assert_eq!(list.objects.len(), before + 1);
        assert_eq!(
            list.objects[last_created(list)].position,
            [300.0, 300.0, 0.0]
        );

        // The sneak power subtracts five times their value apiece; every
        // coarse cell is negative, and the deterministic zero initial
        // `bestPos` leaves the fine grid centered on the origin. Its
        // symmetric empty average has length zero, so nothing fires.
        let after_non_sneak = list.objects.len();
        fire(list, ctx, player, b"SneakNoAdjustPower").unwrap();
        assert_eq!(list.objects.len(), after_non_sneak);
    });
}

#[test]
fn cluster_mines_choose_center_flank_or_backdoor_and_mine_the_base_edge() {
    let waypoints = vec![
        waypoint(1, b"Center2", 400.0, 500.0),
        waypoint(2, b"Flank2", 500.0, 400.0),
        waypoint(3, b"Backdoor2", 400.0, 300.0),
    ];
    for (mode, expected) in [
        (0, [400.0, 500.0, 0.0]),
        (1, [500.0, 400.0, 0.0]),
        (2, [400.0, 300.0, 0.0]),
    ] {
        let random = random_whose_next_is(mode, 0, 2);
        with_game(waypoints.clone(), move |list, ctx, player, enemy| {
            ctx.frame = 10;
            ctx.players.players[player].current_enemy = Some(enemy);
            ctx.players.players[player].mp_start_index = 1;
            if let Some(ai) = &mut ctx.players.players[player].ai {
                ai.kind = iron_dunes_logic::player::AiKind::Skirmish;
                ai.base_center = [400.0, 400.0];
                ai.base_radius = 100.0;
                ai.base_center_set = true;
            }
            spawn(list, ctx, player, b"ClusterLauncher", [20.0, 20.0, 0.0]);
            spawn(list, ctx, enemy, b"TestStructure", [700.0, 400.0, 0.0]);
            let before = list.objects.len();
            *ctx.random = random;

            fire(list, ctx, player, b"ClusterPower").unwrap();

            assert_eq!(list.objects.len(), before + 1);
            assert_eq!(list.objects[last_created(list)].position, expected);
        });
    }
}

#[test]
fn cluster_mines_without_a_path_use_the_enemy_structure_center() {
    with_game(Vec::new(), |list, ctx, player, enemy| {
        ctx.frame = 10;
        ctx.players.players[player].current_enemy = Some(enemy);
        ctx.players.players[player].mp_start_index = 1;
        if let Some(ai) = &mut ctx.players.players[player].ai {
            ai.kind = iron_dunes_logic::player::AiKind::Skirmish;
            ai.base_center = [400.0, 400.0];
            ai.base_radius = 100.0;
            ai.base_center_set = true;
        }
        spawn(list, ctx, player, b"ClusterLauncher", [20.0, 20.0, 0.0]);
        spawn(list, ctx, enemy, b"TestStructure", [700.0, 400.0, 0.0]);
        let before = list.objects.len();
        *ctx.random = random_whose_next_is(0, 0, 2);

        fire(list, ctx, player, b"ClusterPower").unwrap();

        // The enemy structure center is (700, 400), directly east of the
        // base, so the target is one base radius east of (400, 400).
        assert_eq!(list.objects.len(), before + 1);
        assert_eq!(
            list.objects[last_created(list)].position,
            [500.0, 400.0, 0.0]
        );
    });
}

#[test]
fn the_fine_grid_uses_x_for_y_as_retail_does() {
    with_game(Vec::new(), |list, ctx, player, enemy| {
        ctx.frame = 100;
        ctx.players.players[player].current_enemy = Some(enemy);
        spawn(list, ctx, player, b"TestLauncher", [20.0, 20.0, 0.0]);
        spawn(list, ctx, enemy, b"TestStructure", [50.0, 50.0, 0.0]);
        spawn(list, ctx, enemy, b"CheapStructure", [150.0, 50.0, 0.0]);
        let before = list.objects.len();

        fire(list, ctx, player, b"TestPower").unwrap();

        // The coarse cell is (100, 50); the fine grid's best is the x=0
        // row, whose y offset is taken from x as well, giving (75, 25).
        // Using y for y would have chosen (75, 50) instead.
        assert_eq!(list.objects.len(), before + 1);
        assert_eq!(list.objects[last_created(list)].position, [75.0, 25.0, 0.0]);
    });
}
