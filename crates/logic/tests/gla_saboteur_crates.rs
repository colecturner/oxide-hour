// The GLA Saboteur's remaining building crates:
// `SabotagePowerPlantCrateCollide`, `SabotageInternetCenterCrateCollide`,
// `SabotageMilitaryFactoryCrateCollide` and
// `SabotageSupplyDropzoneCrateCollide`, exercised through the stock-shaped
// saboteur's AI goal and the real partition collision path.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy;
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::ocl::OclUpdate;
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::properties::FOREVER;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `DISABLED_HACKED` and `DISABLED_UNDERPOWERED`.
const DISABLED_HACKED: usize = 1;
const DISABLED_UNDERPOWERED: usize = 6;

const OBJECTS: &str = "\
PlayerTemplate FactionGLA
  Side = GLA
  PlayableSide = Yes
End
ObjectCreationList OCL_Empty
End
Object GLAInfantrySaboteur
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SabotagePowerPlantCrateCollide SabotageTag_Power
    BuildingPickup = Yes
    SabotagePowerDuration = 1000
  End
  Behavior = SabotageInternetCenterCrateCollide SabotageTag_Internet
    BuildingPickup = Yes
    SabotageDuration = 1000
  End
  Behavior = SabotageMilitaryFactoryCrateCollide SabotageTag_Factory
    BuildingPickup = Yes
    SabotageDuration = 1000
  End
  Behavior = SabotageSupplyDropzoneCrateCollide SabotageTag_Dropzone
    BuildingPickup = Yes
    StealCashAmount = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
End
Object PowerPlant
  KindOf = STRUCTURE FS_POWER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PoweredStructure
  KindOf = STRUCTURE POWERED
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object InternetCenter
  KindOf = STRUCTURE FS_INTERNET_CENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = InternetHackContain ModuleTag_Contain
    Slots = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Hacker
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
End
Object MilitaryFactory
  KindOf = STRUCTURE FS_WARFACTORY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SupplyDropzone
  KindOf = STRUCTURE FS_SUPPLY_DROPZONE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_Empty
    MinDelay = 1000
    MaxDelay = 4000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player, `Player_1` and `Player_2`, all GLA.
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
            DictValue::AsciiString("FactionGLA".into()),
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
        frame: 100,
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
    f(&mut list, &mut ctx, human, computer);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player].default_team.unwrap()
}

fn set_ai_goal(list: &mut ObjectList, object: usize, goal: u32) {
    let module = pathfind::ai_module(list, object).expect("an AI");
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        panic!("an AI module");
    };
    ai.machine.as_mut().expect("an AI machine").goal_object = goal;
}

fn put_inside(list: &mut ObjectList, container: usize, riders: &[usize]) {
    let module = list.objects[container]
        .modules
        .iter()
        .position(|module| matches!(module.state, ModuleState::Transport(_)))
        .expect("an InternetHackContain");
    let ModuleState::Transport(state) = &mut list.objects[container].modules[module].state else {
        panic!("an InternetHackContain");
    };
    state.contained.extend_from_slice(riders);
    for &rider in riders {
        list.objects[rider].contained_by = Some(container);
    }
}

fn ocl_state(list: &ObjectList, object: usize) -> &OclUpdate {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Ocl(state) => Some(state),
            _ => None,
        })
        .expect("an OCLUpdate module")
}

#[test]
fn a_stock_saboteur_sabotages_an_enemy_power_plant_and_browns_the_owner_out() {
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        ctx.players.players[computer].radar_count = 1;
        ctx.players.players[computer].energy_production = 0;
        ctx.players.players[computer].energy_consumption = 10;
        let powered = spawn(
            list,
            ctx,
            b"PoweredStructure",
            Some(computer_team),
            [160.0, 160.0, 0.0],
        );
        let saboteur = spawn(
            list,
            ctx,
            b"GLAInfantrySaboteur",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let plant = spawn(
            list,
            ctx,
            b"PowerPlant",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        set_ai_goal(list, saboteur, list.objects[plant].id);

        partition::update(list, ctx).unwrap();

        assert_eq!(
            ctx.players.players[computer].power_sabotaged_till_frame,
            130
        );
        assert!(ctx.players.players[computer].radar_disabled);
        assert!(!ctx.players.players[computer].has_radar());
        assert_ne!(
            list.objects[powered].disabled_mask & (1 << DISABLED_UNDERPOWERED),
            0
        );
        assert_eq!(
            list.objects[powered].disabled_till_frame[DISABLED_UNDERPOWERED],
            FOREVER
        );
        assert_ne!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
    });
}

#[test]
fn a_non_goal_power_plant_is_left_alone() {
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let goal = spawn(
            list,
            ctx,
            b"PoweredStructure",
            Some(computer_team),
            [160.0, 160.0, 0.0],
        );
        let saboteur = spawn(
            list,
            ctx,
            b"GLAInfantrySaboteur",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let plant = spawn(
            list,
            ctx,
            b"PowerPlant",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        set_ai_goal(list, saboteur, list.objects[goal].id);

        partition::update(list, ctx).unwrap();

        assert_eq!(ctx.players.players[computer].power_sabotaged_till_frame, 0);
        assert_eq!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
        assert_eq!(list.objects[plant].disabled_mask, 0);
    });
}

#[test]
fn an_internet_center_and_each_contained_hacker_are_disabled_hacked() {
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let saboteur = spawn(
            list,
            ctx,
            b"GLAInfantrySaboteur",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let center = spawn(
            list,
            ctx,
            b"InternetCenter",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        let first = spawn(
            list,
            ctx,
            b"Hacker",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        let second = spawn(
            list,
            ctx,
            b"Hacker",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        put_inside(list, center, &[first, second]);
        set_ai_goal(list, saboteur, list.objects[center].id);

        partition::update(list, ctx).unwrap();

        for object in [center, first, second] {
            assert_eq!(
                list.objects[object].disabled_till_frame[DISABLED_HACKED], 130,
                "object {object} must be disabled until the configured frame"
            );
            assert_ne!(
                list.objects[object].disabled_mask & (1 << DISABLED_HACKED),
                0
            );
        }
        assert_ne!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
    });
}

#[test]
fn a_military_factory_is_disabled_hacked_until_the_configured_frame() {
    with_game(|list, ctx, human, computer| {
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let saboteur = spawn(
            list,
            ctx,
            b"GLAInfantrySaboteur",
            Some(human_team),
            [100.0, 100.0, 0.0],
        );
        let factory = spawn(
            list,
            ctx,
            b"MilitaryFactory",
            Some(computer_team),
            [104.0, 100.0, 0.0],
        );
        set_ai_goal(list, saboteur, list.objects[factory].id);

        partition::update(list, ctx).unwrap();

        assert_eq!(
            list.objects[factory].disabled_till_frame[DISABLED_HACKED],
            130
        );
        assert_ne!(
            list.objects[factory].disabled_mask & (1 << DISABLED_HACKED),
            0
        );
        assert_ne!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);

        // `Object::checkDisabledStatus` clears the bit once the configured
        // frame has come.
        ctx.frame = 130;
        frame::check_disabled_status(list, ctx).unwrap();
        assert_eq!(
            list.objects[factory].disabled_mask & (1 << DISABLED_HACKED),
            0
        );
    });
}

#[test]
fn a_supply_dropzone_timer_resets_and_its_cash_is_stolen() {
    for (held, stolen) in [(1500, 1000), (400, 400)] {
        with_game(|list, ctx, human, computer| {
            let human_team = team(ctx, human);
            let computer_team = team(ctx, computer);
            ctx.players.players[human].money = 0;
            ctx.players.players[human].money_earned = 0;
            ctx.players.players[computer].money = held;
            let saboteur = spawn(
                list,
                ctx,
                b"GLAInfantrySaboteur",
                Some(human_team),
                [100.0, 100.0, 0.0],
            );
            let dropzone = spawn(
                list,
                ctx,
                b"SupplyDropzone",
                Some(computer_team),
                [104.0, 100.0, 0.0],
            );
            // Make the reset visible even though a new OCLUpdate starts at 0.
            {
                let module = list.objects[dropzone]
                    .modules
                    .iter()
                    .position(|module| matches!(module.state, ModuleState::Ocl(_)))
                    .expect("an OCLUpdate module");
                let ModuleState::Ocl(state) = &mut list.objects[dropzone].modules[module].state
                else {
                    panic!("an OCLUpdate module");
                };
                state.next_creation_frame = 7;
                state.timer_started_frame = 3;
            }
            set_ai_goal(list, saboteur, list.objects[dropzone].id);
            // `OCLUpdate::resetTimer` draws once from MinDelay..=MaxDelay.
            let mut expected_random = ctx.random.clone();
            let expected_delay = expected_random.inclusive_i32(30, 120) as u32;
            assert!((30..=120).contains(&expected_delay));

            partition::update(list, ctx).unwrap();

            assert_eq!(ctx.players.players[computer].money, held - stolen);
            assert_eq!(ctx.players.players[human].money, stolen);
            assert_eq!(ctx.players.players[human].money_earned, stolen as i32);
            let state = ocl_state(list, dropzone);
            assert_eq!(state.timer_started_frame, 100);
            assert_eq!(state.next_creation_frame, 100 + expected_delay);
            assert_ne!(list.objects[saboteur].status & status_bit("DESTROYED"), 0);
            destroy::process_destroy_list(list, ctx).unwrap();
            assert!(!list.objects[dropzone].effectively_dead);
        });
    }
}
