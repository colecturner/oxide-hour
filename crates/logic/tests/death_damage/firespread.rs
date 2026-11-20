// `FireSpreadUpdate`: a burning object's spreading try makes its embers,
// ignores what cannot catch fire, and ignites the closest object that can.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::art::condition_bit;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::flammable::FlammabilityStatus;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Ember
  KindOf = INERT
End
ObjectCreationList OCL_Embers
  CreateObject
    ObjectNames = Ember
  End
End
Object SourceOneFrame
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = FlammableUpdate ModuleTag_Flammable
    FlameDamageLimit = 1.0
    AflameDuration = 100000
    AflameDamageDelay = 0
    BurnedDelay = 0
  End
  Behavior = FireSpreadUpdate ModuleTag_Spread
    MinSpreadDelay = 1
    MaxSpreadDelay = 1
    SpreadTryRange = 50.0
  End
End
Object SourceThreeFrames
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = FlammableUpdate ModuleTag_Flammable
    FlameDamageLimit = 1.0
    AflameDuration = 100000
    AflameDamageDelay = 0
    BurnedDelay = 0
  End
  Behavior = FireSpreadUpdate ModuleTag_Spread
    MinSpreadDelay = 100
    MaxSpreadDelay = 100
    SpreadTryRange = 50.0
  End
End
Object SourceZeroDelay
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = FlammableUpdate ModuleTag_Flammable
    FlameDamageLimit = 1.0
    AflameDuration = 100000
    AflameDamageDelay = 0
    BurnedDelay = 0
  End
  Behavior = FireSpreadUpdate ModuleTag_Spread
    OCLEmbers = OCL_Embers
    MinSpreadDelay = 0
    MaxSpreadDelay = 0
    SpreadTryRange = 0.0
  End
End
Object SourceEmbers
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = FlammableUpdate ModuleTag_Flammable
    FlameDamageLimit = 1.0
    AflameDuration = 100000
    AflameDamageDelay = 0
    BurnedDelay = 0
  End
  Behavior = FireSpreadUpdate ModuleTag_Spread
    OCLEmbers = OCL_Embers
    MinSpreadDelay = 60
    MaxSpreadDelay = 60
    SpreadTryRange = 0.0
  End
End
Object Target
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = FlammableUpdate ModuleTag_Flammable
    FlameDamageLimit = 1.0
    AflameDuration = 100000
    AflameDamageDelay = 0
    BurnedDelay = 0
  End
End
Object TargetDuplicate
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = FlammableUpdate ModuleTag_First
    FlameDamageLimit = 1.0
    AflameDuration = 3000
    AflameDamageDelay = 0
    BurnedDelay = 0
  End
  Behavior = FlammableUpdate ModuleTag_Second
    FlameDamageLimit = 1.0
    AflameDuration = 6000
    AflameDamageDelay = 0
    BurnedDelay = 0
  End
End
Object ShortBurn
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = FlammableUpdate ModuleTag_Flammable
    FlameDamageLimit = 1.0
    AflameDuration = 300
    AflameDamageDelay = 0
    BurnedDelay = 100
  End
End
Object TargetNoFlammable
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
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

/// A game whose partition covers 1000 world units each way, with the
/// context a test can use.
fn with_game(f: impl for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>)) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.global_data.partition_cell_size = 20.0;
    let height_map = WorldHeightMap {
        width: 101,
        height: 101,
        data: vec![0; 101 * 101],
        boundaries: vec![(100, 100)],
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
    f(&mut list, &mut ctx);
}

fn make(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    let team = ctx.players.players[1].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    list.objects[object].position = position;
    object
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

fn ignite(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    let damage = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "FLAME")
            .unwrap(),
        death_type: DEATH_NAMES
            .iter()
            .position(|&name| name == "BURNED")
            .unwrap(),
        source: None,
        amount: 100.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &damage).unwrap();
    assert_ne!(list.objects[object].status & status_bit("AFLAME"), 0);
}

fn flammable_statuses(list: &ObjectList, object: usize) -> Vec<FlammabilityStatus> {
    list.objects[object]
        .modules
        .iter()
        .filter_map(|module| match &module.state {
            ModuleState::Flammable(state) => Some(state.status),
            _ => None,
        })
        .collect()
}

fn set_flammable_status(
    list: &mut ObjectList,
    object: usize,
    index: usize,
    status: FlammabilityStatus,
) {
    let module = list.objects[object]
        .modules
        .iter()
        .enumerate()
        .filter(|(_, module)| matches!(module.state, ModuleState::Flammable(_)))
        .nth(index)
        .map(|(module, _)| module)
        .unwrap();
    let ModuleState::Flammable(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("a FlammableUpdate");
    };
    state.status = status;
}

fn ember_count(list: &ObjectList, ctx: &NewObjectContext<'_>) -> usize {
    let ember = ctx.things.find_index(b"Ember").unwrap();
    list.objects.iter().filter(|o| o.template == ember).count()
}

/// `FlammableUpdate::tryToIgnite` sets `MODELCONDITION_AFLAME`, `update`
/// sets `SMOLDERING` once burned and clears `AFLAME` when the fire is out
/// (`reference/ea-FlammableUpdate.cpp:146-166, 199-201`). A container
/// redeploys its riders on such a change: ShockWave crafted x2's Overlord
/// 33874 caught fire on 17406, and retail moved its propaganda tower.
#[test]
fn burning_sets_and_clears_the_aflame_and_smoldering_conditions() {
    with_game(|list, ctx| {
        let aflame = condition_bit("AFLAME");
        let smoldering = condition_bit("SMOLDERING");
        let object = make(list, ctx, b"ShortBurn", [100.0, 100.0, 0.0]);
        assert_eq!(
            list.objects[object].module_conditions & (aflame | smoldering),
            0
        );
        ignite(list, ctx, object);
        assert_ne!(list.objects[object].module_conditions & aflame, 0);
        let mut saw_smoldering_while_aflame = false;
        for _ in 0..30 {
            step(list, ctx);
            let c = list.objects[object].module_conditions;
            if c & smoldering != 0 && c & aflame != 0 {
                saw_smoldering_while_aflame = true;
            }
        }
        assert!(saw_smoldering_while_aflame);
        let c = list.objects[object].module_conditions;
        assert_eq!(c & aflame, 0);
        assert_ne!(c & smoldering, 0);
        assert_eq!(list.objects[object].status & status_bit("AFLAME"), 0);
        assert_eq!(
            flammable_statuses(list, object),
            vec![FlammabilityStatus::Burned]
        );
    });
}

#[test]
fn a_burning_source_ignites_the_nearest_target_on_its_delay_frame() {
    with_game(|list, ctx| {
        let source = make(list, ctx, b"SourceThreeFrames", [100.0, 100.0, 0.0]);
        let target = make(list, ctx, b"Target", [120.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ignite(list, ctx, source);

        // The first three updates are frames 0, 1 and 2: still before the
        // delay's frame 3.
        for _ in 0..3 {
            assert_eq!(
                flammable_statuses(list, target),
                vec![FlammabilityStatus::Normal]
            );
            step(list, ctx);
        }
        assert_eq!(ctx.frame, 3);
        assert_eq!(
            flammable_statuses(list, target),
            vec![FlammabilityStatus::Normal]
        );

        // Frame 3 is the spreading try.
        step(list, ctx);
        assert_eq!(ctx.frame, 4);
        assert_eq!(
            flammable_statuses(list, target),
            vec![FlammabilityStatus::Aflame]
        );
        assert_ne!(list.objects[target].status & status_bit("AFLAME"), 0);
    });
}

#[test]
fn a_source_that_is_not_aflame_never_spreads() {
    with_game(|list, ctx| {
        make(list, ctx, b"SourceOneFrame", [100.0, 100.0, 0.0]);
        let target = make(list, ctx, b"Target", [120.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();

        for _ in 0..8 {
            step(list, ctx);
        }
        assert_eq!(
            flammable_statuses(list, target),
            vec![FlammabilityStatus::Normal]
        );
        assert_eq!(list.objects[target].status & status_bit("AFLAME"), 0);
    });
}

#[test]
fn a_target_outside_the_spread_range_does_not_ignite() {
    with_game(|list, ctx| {
        let source = make(list, ctx, b"SourceOneFrame", [100.0, 100.0, 0.0]);
        let target = make(list, ctx, b"Target", [400.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ignite(list, ctx, source);

        for _ in 0..8 {
            step(list, ctx);
        }
        assert_eq!(
            flammable_statuses(list, target),
            vec![FlammabilityStatus::Normal]
        );
    });
}

#[test]
fn aflame_burned_and_nonflammable_targets_are_not_ignited() {
    with_game(|list, ctx| {
        let aflame_source = make(list, ctx, b"SourceOneFrame", [100.0, 100.0, 0.0]);
        let aflame = make(list, ctx, b"Target", [120.0, 100.0, 0.0]);
        let burned_source = make(list, ctx, b"SourceOneFrame", [400.0, 100.0, 0.0]);
        let burned = make(list, ctx, b"Target", [420.0, 100.0, 0.0]);
        let plain_source = make(list, ctx, b"SourceOneFrame", [700.0, 100.0, 0.0]);
        let plain = make(list, ctx, b"TargetNoFlammable", [720.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();

        set_flammable_status(list, aflame, 0, FlammabilityStatus::Aflame);
        list.objects[aflame].status |= status_bit("AFLAME");
        set_flammable_status(list, burned, 0, FlammabilityStatus::Burned);
        list.objects[burned].status |= status_bit("BURNED");

        ignite(list, ctx, aflame_source);
        ignite(list, ctx, burned_source);
        ignite(list, ctx, plain_source);
        for _ in 0..8 {
            step(list, ctx);
        }

        assert_eq!(
            flammable_statuses(list, aflame),
            vec![FlammabilityStatus::Aflame]
        );
        assert_eq!(
            flammable_statuses(list, burned),
            vec![FlammabilityStatus::Burned]
        );
        assert_eq!(list.objects[plain].status & status_bit("AFLAME"), 0);
    });
}

#[test]
fn the_nearest_of_two_targets_is_ignited() {
    with_game(|list, ctx| {
        let source = make(list, ctx, b"SourceOneFrame", [100.0, 100.0, 0.0]);
        let near = make(list, ctx, b"Target", [110.0, 100.0, 0.0]);
        let far = make(list, ctx, b"Target", [140.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ignite(list, ctx, source);

        // The first try is frame 1: it takes the near target, not the far
        // one. The next try would find the near one already aflame.
        for _ in 0..2 {
            step(list, ctx);
        }
        assert_eq!(
            flammable_statuses(list, near),
            vec![FlammabilityStatus::Aflame]
        );
        assert_eq!(
            flammable_statuses(list, far),
            vec![FlammabilityStatus::Normal]
        );
    });
}

#[test]
fn embers_are_created_on_every_spread_try_only_while_aflame() {
    with_game(|list, ctx| {
        let source = make(list, ctx, b"SourceEmbers", [100.0, 100.0, 0.0]);
        make(list, ctx, b"SourceEmbers", [400.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ignite(list, ctx, source);

        // The delay is 60 ms, two frames: the tries are frames 2, 4 and 6.
        let mut counts = Vec::new();
        while ctx.frame <= 6 {
            step(list, ctx);
            counts.push(ember_count(list, ctx));
        }
        assert_eq!(counts, vec![0, 0, 1, 1, 2, 2, 3]);
    });
}

#[test]
fn a_delay_below_one_frame_clamps_to_one() {
    with_game(|list, ctx| {
        let source = make(list, ctx, b"SourceZeroDelay", [100.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ignite(list, ctx, source);

        // Zero milliseconds is zero frames, clamped to one: a try each frame
        // starting with frame 1.
        let mut counts = Vec::new();
        for _ in 0..4 {
            step(list, ctx);
            counts.push(ember_count(list, ctx));
        }
        assert_eq!(counts, vec![0, 1, 2, 3]);
    });
}

#[test]
fn the_first_flammable_update_module_is_the_one_ignited() {
    with_game(|list, ctx| {
        let source = make(list, ctx, b"SourceOneFrame", [100.0, 100.0, 0.0]);
        let target = make(list, ctx, b"TargetDuplicate", [120.0, 100.0, 0.0]);
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        ignite(list, ctx, source);

        for _ in 0..2 {
            step(list, ctx);
        }
        assert_eq!(
            flammable_statuses(list, target),
            vec![FlammabilityStatus::Aflame, FlammabilityStatus::Normal]
        );
        assert_ne!(list.objects[target].status & status_bit("AFLAME"), 0);
    });
}
