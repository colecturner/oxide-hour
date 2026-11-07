// `SpawnBehavior::createSpawn`'s remaining ported stops: a spawner without
// an exit (DEBUG_ASSERTCRASH then FALSE), a spawner with no template name or
// one that names no template (the constructor's first-name dereference and
// `ThingFactory::newObject`'s bad argument), and a contain's several exit
// paths. The objects go through the real INI and object lifecycle.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::spawn::{Spawn, NONE_SPAWNED_YET};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::update::UpdateRef;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object NoExitSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = Slave
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object NoTemplateSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object MissingTemplateSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = MissingSlave
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object MultiExitSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 4
    AllowInsideKindOf = INFANTRY
    DoorOpenTime = 0
    NumberOfExitPaths = 2
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 2
    SpawnTemplateName = Slave
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object MobMultiExitSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MobNexusContain ModuleTag_Contain
    Slots = 4
    DoorOpenTime = 0
    NumberOfExitPaths = 2
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 2
    SpawnTemplateName = Slave
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
End
Object Slave
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 4.0
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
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
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
}

/// Sleep a module past the frames under test: a mob nexus's own update is
/// unported; only its exit interface is the subject here.
fn sleep_module(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, name: &[u8]) {
    let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| match m.kind {
            ModuleKind::Behavior(i) => nuggets[i].name == name,
            _ => false,
        })
        .expect("a behavior module");
    let phase = list.objects[object].modules[module].update_phase(nuggets);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        ctx.frame,
        1000,
        phase,
    );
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

fn spawn_of(list: &ObjectList, object: usize) -> &Spawn {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        })
        .expect("a SpawnBehavior")
}

fn set_spawn_which_exit_path(list: &mut ObjectList, object: usize, which: i32) {
    let spawn = spawn_of_mut(list, object);
    spawn.contain_which_exit_path = which;
}

fn spawn_of_mut(list: &mut ObjectList, object: usize) -> &mut Spawn {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Spawn(_)))
        .expect("a SpawnBehavior");
    let ModuleState::Spawn(spawn) = &mut list.objects[object].modules[module].state else {
        unreachable!("a SpawnBehavior");
    };
    spawn
}

fn spawn_ids(list: &ObjectList, object: usize) -> Vec<ObjectId> {
    spawn_of(list, object).spawn_ids.clone()
}

fn transport_which_exit_path(list: &ObjectList, object: usize) -> i32 {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) => Some(contain.which_exit_path),
            _ => None,
        })
        .expect("a TransportContain")
}

fn set_transport_which_exit_path(list: &mut ObjectList, object: usize, which: i32) {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a TransportContain");
    let ModuleState::Transport(contain) = &mut list.objects[object].modules[module].state else {
        unreachable!("a TransportContain");
    };
    contain.which_exit_path = which;
}

#[test]
fn a_spawner_without_an_exit_makes_nothing_and_keeps_its_time() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(list, ctx, b"NoExitSpawner", team, [100.0, 100.0, 0.0]);

        ctx.frame = 1;
        update_objects(list, ctx).unwrap();

        let spawn = spawn_of(list, spawner);
        assert!(spawn.spawn_ids.is_empty());
        assert_eq!(spawn.spawn_count, NONE_SPAWNED_YET);
        assert_eq!(
            spawn.replacement_times,
            vec![0],
            "createSpawn returns FALSE before dropping the replacement time"
        );
        assert_eq!(spawn.frames_to_wait, 15);
    });
}

#[test]
fn a_spawner_without_a_template_is_invalid_data() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(list, ctx, b"NoTemplateSpawner", team, [100.0, 100.0, 0.0]);
        let count = list.objects.len();

        ctx.frame = 1;
        let error = update_objects(list, ctx).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "a spawner without a template");
        assert_eq!(list.objects.len(), count);
        assert!(spawn_ids(list, spawner).is_empty());
    });
}

#[test]
fn a_spawner_template_that_names_nothing_is_invalid_data() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(
            list,
            ctx,
            b"MissingTemplateSpawner",
            team,
            [100.0, 100.0, 0.0],
        );
        let count = list.objects.len();

        ctx.frame = 1;
        let error = update_objects(list, ctx).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
        assert_eq!(error.to_string(), "a spawner's missing template");
        assert_eq!(list.objects.len(), count);
        assert!(spawn_ids(list, spawner).is_empty());
    });
}

#[test]
fn a_contain_cycles_through_its_exit_paths() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(list, ctx, b"MultiExitSpawner", team, [100.0, 100.0, 0.0]);
        // `m_whichExitPath` starts at one; start at two so both steps of
        // the cycle are visible (two -> one -> two).
        set_transport_which_exit_path(list, spawner, 2);

        // SpawnNumber 2 with no initial burst makes the times 0 and 1, so
        // the first slave leaves on frame 1 and the second once the
        // half-second wait is over. Update every frame so the spawn
        // module's own countdown advances.
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        assert_eq!(spawn_ids(list, spawner).len(), 1);
        assert_eq!(transport_which_exit_path(list, spawner), 1);

        for frame in 2..=16 {
            ctx.frame = frame;
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(spawn_ids(list, spawner).len(), 2);
        assert_eq!(transport_which_exit_path(list, spawner), 2);
    });
}

#[test]
fn a_mob_nexus_contain_keeps_its_exit_path_cycle_in_the_spawner() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(list, ctx, b"MobMultiExitSpawner", team, [100.0, 100.0, 0.0]);
        sleep_module(list, ctx, spawner, b"MobNexusContain");
        // A mob nexus's own module state is not modeled, so its
        // `m_whichExitPath` lives in the SpawnBehavior that makes the
        // slaves.
        set_spawn_which_exit_path(list, spawner, 2);

        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        assert_eq!(spawn_ids(list, spawner).len(), 1);
        assert_eq!(spawn_of(list, spawner).contain_which_exit_path, 1);

        for frame in 2..=16 {
            ctx.frame = frame;
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(spawn_ids(list, spawner).len(), 2);
        assert_eq!(spawn_of(list, spawner).contain_which_exit_path, 2);
    });
}
