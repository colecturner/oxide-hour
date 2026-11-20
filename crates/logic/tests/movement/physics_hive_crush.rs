// `PhysicsBehavior::checkForOverlapCollision`'s first touch gives its
// crushee a zero-amount `DAMAGE_CRUSH`; `HiveStructureBody::attemptDamage`
// passes that hit to the slave nearest the crusher, or swallows it when
// the hive has no slave and `SwallowDamageTypesIfSlavesNotExisting`
// includes crush. The damage event is observed through the repulsor
// status bit: retail only records the last damage
// source when the amount is positive or the hit kills
// (`ActiveBody.cpp`'s `amount > 0.0f || m_kill` block), so a zero-amount
// hit reaches the slave's body but does not change its health or last
// damage source.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{health, BodyGlobals};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io;

/// `OBJECT_STATUS_REPULSOR`.
const OBJECT_STATUS_REPULSOR: u128 = 1 << 9;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Crusher
  KindOf = VEHICLE
  CrusherLevel = 2
  CrushableLevel = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object Hive
  KindOf = STRUCTURE IMMOBILE CAN_BE_REPULSED
  CrusherLevel = 0
  CrushableLevel = 0
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:0 Y:0 Z:0
    NaturalRallyPoint = X:10 Y:0 Z:0
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 2
    SpawnReplaceDelay = 100000
    InitialBurst = 2
    SpawnTemplateName = Slave
  End
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    PropagateDamageTypesToSlavesWhenExisting = NONE +CRUSH
    SwallowDamageTypesIfSlavesNotExisting = NONE +CRUSH
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object SwallowingHive
  KindOf = STRUCTURE IMMOBILE CAN_BE_REPULSED
  CrusherLevel = 0
  CrushableLevel = 0
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 0
  End
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    PropagateDamageTypesToSlavesWhenExisting = NONE +CRUSH
    SwallowDamageTypesIfSlavesNotExisting = NONE +CRUSH
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object NonSwallowingHive
  KindOf = STRUCTURE IMMOBILE CAN_BE_REPULSED
  CrusherLevel = 0
  CrushableLevel = 0
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 0
  End
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    PropagateDamageTypesToSlavesWhenExisting = NONE +CRUSH
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
Object Slave
  KindOf = INFANTRY CAN_BE_REPULSED
  CrusherLevel = 0
  CrushableLevel = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 50
    InitialHealth = 50
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryHeight = 5
End
Object Repulsable
  KindOf = CAN_BE_REPULSED
  CrusherLevel = 0
  CrushableLevel = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 10
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("HiveOwner", false), ("CrusherOwner", false)] {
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
    // The crusher's player sees the hive's player as an enemy, so it may
    // crush the hive.
    players.players[1]
        .relations
        .insert(2, Relationship::Enemies);
    players.players[2]
        .relations
        .insert(1, Relationship::Enemies);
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
        enable_repulsors: true,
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
    f(&mut list, &mut ctx);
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

fn make_crusher(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    pos: [f32; 3],
    velocity: [f32; 3],
) -> usize {
    let crusher = spawn(list, ctx, b"Crusher", team, pos);
    let module = list.objects[crusher]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module");
    let ModuleState::Physics(p) = &mut list.objects[crusher].modules[module].state else {
        unreachable!("a physics module")
    };
    p.vel = velocity;
    crusher
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    let result = update_objects(list, ctx);
    assert!(
        !result
            .as_ref()
            .err()
            .is_some_and(|e| e.kind() == io::ErrorKind::Unsupported),
        "{result:?}"
    );
    result
}

/// A hive's two slaves, made by its `SpawnBehavior`.
fn two_slaves(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    hive: usize,
) -> (usize, usize) {
    for _ in 0..3 {
        run(list, ctx).unwrap();
    }
    let ids = list.objects[hive]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
            _ => None,
        })
        .expect("a SpawnBehavior")
        .into_iter()
        .filter_map(|id| list.find(id))
        .collect::<Vec<_>>();
    assert_eq!(ids.len(), 2, "the hive made both slaves");
    (ids[0], ids[1])
}

fn current_overlap(list: &ObjectList, object: usize) -> u32 {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module");
    match &list.objects[object].modules[module].state {
        ModuleState::Physics(p) => p.current_overlap,
        _ => unreachable!("a physics module"),
    }
}

fn last_damage_source(list: &ObjectList, object: usize) -> Option<u32> {
    let body = list.objects[object].body?;
    match &list.objects[object].modules[body].state {
        ModuleState::ActiveBody(body) => Some(body.last_damage_source),
        _ => None,
    }
}

#[test]
fn a_zero_amount_crush_reaches_the_slave_nearest_the_crusher() {
    with_game(|list, ctx| {
        let hive_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let hive = spawn(list, ctx, b"Hive", hive_team, [105.0, 100.0, 0.0]);
        let (closer, farther) = two_slaves(list, ctx, hive);
        // The two slaves are 50 and 100 from the crusher's first position.
        set_position(list, ctx, closer, [154.0, 100.0, 0.0]).unwrap();
        set_position(list, ctx, farther, [204.0, 100.0, 0.0]).unwrap();
        make_crusher(
            list,
            ctx,
            crusher_team,
            [104.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );

        run(list, ctx).unwrap();

        // The amount is zero, so no health changes and retail records no
        // last damage source; the closer slave's body still received the
        // hit, which scares a repulsable one. The hive did not take it.
        assert_eq!(health(&list.objects[hive]), 100.0);
        assert_eq!(health(&list.objects[closer]), 50.0);
        assert_eq!(health(&list.objects[farther]), 50.0);
        assert_ne!(list.objects[closer].status & OBJECT_STATUS_REPULSOR, 0);
        assert_eq!(list.objects[farther].status & OBJECT_STATUS_REPULSOR, 0);
        assert_eq!(list.objects[hive].status & OBJECT_STATUS_REPULSOR, 0);
        assert_eq!(
            last_damage_source(list, closer),
            Some(oxide_hour_logic::object::INVALID_ID)
        );
    });
}

#[test]
fn a_hive_without_slaves_swallows_a_crush_it_is_told_to() {
    with_game(|list, ctx| {
        let hive_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let hive = spawn(list, ctx, b"SwallowingHive", hive_team, [105.0, 100.0, 0.0]);
        // Let the hive's partition cells exist before the crusher is made,
        // as they would by the time anything moves into it.
        run(list, ctx).unwrap();
        let crusher = make_crusher(
            list,
            ctx,
            crusher_team,
            [104.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );

        run(list, ctx).unwrap();

        // The crusher did touch the hive.
        assert_eq!(current_overlap(list, crusher), list.objects[hive].id);
        assert_eq!(health(&list.objects[hive]), 100.0);
        // Swallowed before the structure body handles it, so not scared.
        assert_eq!(list.objects[hive].status & OBJECT_STATUS_REPULSOR, 0);
    });
}

#[test]
fn a_hive_without_slaves_or_swallowing_takes_the_zero_damage() {
    with_game(|list, ctx| {
        let hive_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let hive = spawn(
            list,
            ctx,
            b"NonSwallowingHive",
            hive_team,
            [105.0, 100.0, 0.0],
        );
        run(list, ctx).unwrap();
        make_crusher(
            list,
            ctx,
            crusher_team,
            [104.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );

        run(list, ctx).unwrap();

        // Nothing to propagate to and no swallow: the structure body takes
        // the zero-amount hit and becomes a repulsor.
        assert_eq!(health(&list.objects[hive]), 100.0);
        assert_ne!(list.objects[hive].status & OBJECT_STATUS_REPULSOR, 0);
    });
}

#[test]
fn a_crushing_hit_passes_nonzero_crush_to_the_nearest_slave() {
    with_game(|list, ctx| {
        let hive_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let hive = spawn(list, ctx, b"Hive", hive_team, [98.0, 100.0, 0.0]);
        let (closer, farther) = two_slaves(list, ctx, hive);
        set_position(list, ctx, closer, [148.0, 100.0, 0.0]).unwrap();
        set_position(list, ctx, farther, [198.0, 100.0, 0.0]).unwrap();
        // First touch at a point behind the crusher is crushed to death;
        // the hive passes the nonzero hit to the closer slave.
        let crusher = make_crusher(
            list,
            ctx,
            crusher_team,
            [101.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );
        let crusher_id = list.objects[crusher].id;

        run(list, ctx).unwrap();

        assert_eq!(health(&list.objects[hive]), 100.0);
        assert!(list.objects[closer].effectively_dead);
        assert_eq!(health(&list.objects[closer]), 0.0);
        assert_eq!(last_damage_source(list, closer), Some(crusher_id));
        assert!(!list.objects[farther].effectively_dead);
        assert_eq!(health(&list.objects[farther]), 50.0);
    });
}

#[test]
fn a_non_hive_repulsable_object_still_becomes_a_repulsor() {
    with_game(|list, ctx| {
        let victim_team = ctx.players.players[1].default_team.unwrap();
        let crusher_team = ctx.players.players[2].default_team.unwrap();
        let victim = spawn(list, ctx, b"Repulsable", victim_team, [105.0, 100.0, 0.0]);
        run(list, ctx).unwrap();
        make_crusher(
            list,
            ctx,
            crusher_team,
            [104.0, 100.0, 0.0],
            [1.0, 0.0, 0.0],
        );

        run(list, ctx).unwrap();

        assert_eq!(health(&list.objects[victim]), 100.0);
        assert_ne!(list.objects[victim].status & OBJECT_STATUS_REPULSOR, 0);
    });
}
