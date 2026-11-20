// `SpawnBehavior`'s contain exit and `SlavedUpdate`'s null current
// locomotor. `Object::getObjectExitInterface` falls back to the object's
// contain (reference/ea-Object.cpp:2559-2582), and `SlavedUpdate::update`
// waits when `getCurLocomotor` is null (reference/ea-SlavedUpdate.cpp).
// The objects go through the real INI and object lifecycle.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::update::UpdateRef;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
Object MobSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MobNexusContain ModuleTag_Contain
    Slots = 2
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = Slave
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object MobDoorSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MobNexusContain ModuleTag_Contain
    Slots = 2
    DoorOpenTime = 0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = Slave
    InitialBurst = 1
    ExitByBudding = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object MobTimedDoorSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MobNexusContain ModuleTag_Contain
    Slots = 2
    DoorOpenTime = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = Slave
    InitialBurst = 1
    ExitByBudding = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object TransportSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    DoorOpenTime = 0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = Slave
    InitialBurst = 1
    ExitByBudding = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryHeight = 10.0
End
Object Slave
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = SlavedUpdate ModuleTag_Slaved
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 4.0
End
Object Master
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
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
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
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

fn spawn_ids(list: &ObjectList, object: usize) -> Vec<ObjectId> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
            _ => None,
        })
        .expect("a SpawnBehavior")
}

/// Sleep a module past the frames under test. A mob nexus's own update is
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

fn enslave(list: &mut ObjectList, slave: usize, master: usize) {
    let module = list.objects[slave]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Slaved { .. }))
        .expect("a SlavedUpdate");
    let master_id = list.objects[master].id;
    let ModuleState::Slaved {
        slaver,
        guard_point_offset,
        frames_to_wait,
        ..
    } = &mut list.objects[slave].modules[module].state
    else {
        unreachable!("a SlavedUpdate module");
    };
    *slaver = master_id;
    *guard_point_offset = [0.0; 3];
    *frames_to_wait = 0;
    list.objects[slave].status |= 1 << 4;
}

fn slave_ai(list: &mut ObjectList, slave: usize) -> &mut oxide_hour_logic::module::AiState {
    let module = list.objects[slave]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(ai) = &mut list.objects[slave].modules[module].state else {
        unreachable!("an AI module");
    };
    ai
}

#[test]
fn a_spawner_with_a_mob_nexus_contain_makes_its_budding_slave() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(list, ctx, b"MobSpawner", team, [100.0, 100.0, 0.0]);
        let spawner_id = list.objects[spawner].id;
        sleep_module(list, ctx, spawner, b"MobNexusContain");

        // `createSpawn` asks for the object's exit before the spawner buds
        // the slave, so this is `getObjectExitInterface`'s contain branch.
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();

        let ids = spawn_ids(list, spawner);
        assert_eq!(ids.len(), 1);
        let made = list.find(ids[0]).expect("a new slave");
        assert_eq!(list.objects[made].producer, spawner_id);
        assert_ne!(
            list.objects[made].status & (1 << 4),
            0,
            "the new slave stays UNSELECTABLE"
        );
    });
}

#[test]
fn a_spawner_leaves_through_its_mob_nexus_contain() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(list, ctx, b"MobDoorSpawner", team, [100.0, 100.0, 0.0]);
        sleep_module(list, ctx, spawner, b"MobNexusContain");

        ctx.frame = 1;
        update_objects(list, ctx).unwrap();

        let ids = spawn_ids(list, spawner);
        assert_eq!(ids.len(), 1);
        let made = list.find(ids[0]).expect("a new slave");
        // With no art, `ExitStart` and `ExitEnd` are the container's own
        // position.
        assert_eq!(list.objects[made].position, list.objects[spawner].position);
        assert_eq!(list.objects[made].layer, list.objects[spawner].layer);
        assert_ne!(
            list.objects[made].status & (1 << 4),
            0,
            "the new slave stays UNSELECTABLE"
        );
    });
}

#[test]
fn a_spawner_contain_door_that_must_close_is_an_explicit_stop() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(list, ctx, b"MobTimedDoorSpawner", team, [100.0, 100.0, 0.0]);
        sleep_module(list, ctx, spawner, b"MobNexusContain");

        ctx.frame = 1;
        let error = update_objects(list, ctx).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(
            error.to_string(),
            "a spawner's contain door with DoorOpenTime is not ported"
        );
    });
}

#[test]
fn a_spawner_leaves_through_its_transport_contain() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let spawner = spawn(list, ctx, b"TransportSpawner", team, [100.0, 100.0, 0.0]);

        ctx.frame = 1;
        update_objects(list, ctx).unwrap();

        let ids = spawn_ids(list, spawner);
        assert_eq!(ids.len(), 1);
        let made = list.find(ids[0]).expect("a new slave");
        assert_eq!(list.objects[made].position, list.objects[spawner].position);
        assert_eq!(list.objects[made].layer, list.objects[spawner].layer);
        // The fresh spawn is not in the contain, so the guarded removal
        // leaves its enslave status alone.
        assert_ne!(
            list.objects[made].status & (1 << 4),
            0,
            "the new slave stays UNSELECTABLE"
        );
    });
}

#[test]
fn an_unknown_slave_locomotor_waits_instead_of_stopping() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("a default team");
        let master = spawn(list, ctx, b"Master", team, [100.0, 100.0, 0.0]);
        let slave = spawn(list, ctx, b"Slave", team, [110.0, 100.0, 0.0]);
        enslave(list, slave, master);
        // The spotting bonus is cleared after `getCurLocomotor`; the
        // unknown cell returns before it.
        list.objects[master].weapon_bonus_condition |= 1 << 6;
        slave_ai(list, slave).current_locomotor = None;
        slave_ai(list, slave).current_locomotor_known = false;
        // Keep the AI from choosing a locomotor in this update, so the
        // slaved module's own null-locomotor branch is what runs.
        sleep_module(list, ctx, slave, b"AIUpdateInterface");

        // Modules woken with `UPDATE_SLEEP_NONE` first run next frame.
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        assert_ne!(
            list.objects[master].weapon_bonus_condition & (1 << 6),
            0,
            "the slave waits before it clears the master's spotting bonus"
        );
        assert!(!slave_ai(list, slave).current_locomotor_known);

        // Once the pathfinder's cell gives the AI a locomotor, the next
        // slaved update runs its normal path (again due on this frame).
        enslave(list, slave, master);
        slave_ai(list, slave).current_locomotor = Some(0);
        slave_ai(list, slave).current_locomotor_known = true;
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[master].weapon_bonus_condition & (1 << 6), 0);
    });
}
