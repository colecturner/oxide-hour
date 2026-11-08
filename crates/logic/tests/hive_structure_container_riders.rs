// `HiveStructureBody::attemptDamage`: with no spawner, damage of a
// propagated type goes to the rider of the hive's container nearest the
// shooter in two dimensions, the first of equals. A `HealContain` keeps no
// open-contain list in this port, so its riders are the objects naming the
// hive as their container, in entry order. A tunnel's or cave's list is
// empty, as its riders are on the shared tracker instead.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Hive
  KindOf = STRUCTURE IMMOBILE
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    PropagateDamageTypesToSlavesWhenExisting = NONE +EXPLOSION
    SwallowDamageTypesIfSlavesNotExisting = NONE +EXPLOSION
  End
  Behavior = HealContain ModuleTag_Contain
    ContainMax = 10
    TimeForFullHeal = 1000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object PropagateOnlyHive
  KindOf = STRUCTURE IMMOBILE
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    PropagateDamageTypesToSlavesWhenExisting = NONE +EXPLOSION
    SwallowDamageTypesIfSlavesNotExisting = NONE
  End
  Behavior = HealContain ModuleTag_Contain
    ContainMax = 10
    TimeForFullHeal = 1000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object TunnelHive
  KindOf = STRUCTURE IMMOBILE
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    PropagateDamageTypesToSlavesWhenExisting = NONE +EXPLOSION
    SwallowDamageTypesIfSlavesNotExisting = NONE +EXPLOSION
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 1000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object CaveHive
  KindOf = STRUCTURE IMMOBILE
  Body = HiveStructureBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    PropagateDamageTypesToSlavesWhenExisting = NONE +EXPLOSION
    SwallowDamageTypesIfSlavesNotExisting = NONE +EXPLOSION
  End
  Behavior = CaveContain ModuleTag_Contain
    CaveIndex = 2
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Rider
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
    let mut list = ObjectList::default();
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
        terrain: None,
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
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[1].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn blow(damage_type: usize, amount: f32, source: usize) -> DamageInfo {
    DamageInfo {
        damage_type,
        death_type: 0,
        source: Some(source),
        amount,
        kill: false,
        status_type: 0,
    }
}

/// The objects naming the hive as their container, in entry order
/// (`contained_by_frame`, ties in object order).
fn contain_in(list: &mut ObjectList, hive: usize, rider: usize, frame: u32) {
    list.objects[rider].contained_by = Some(hive);
    list.objects[rider].contained_by_frame = frame;
}

#[test]
fn explosion_damage_goes_to_the_rider_nearest_the_shooter() {
    with_game(|list, ctx| {
        let hive = spawn(list, ctx, b"Hive", [100.0, 100.0, 0.0]);
        let near = spawn(list, ctx, b"Rider", [10.0, 0.0, 0.0]);
        let far = spawn(list, ctx, b"Rider", [50.0, 0.0, 0.0]);
        let shooter = spawn(list, ctx, b"Rider", [0.0, 0.0, 0.0]);
        contain_in(list, hive, near, 0);
        contain_in(list, hive, far, 1);

        let explosion = damage_type("EXPLOSION");
        attempt_damage(list, ctx, hive, &blow(explosion, 25.0, shooter)).unwrap();

        assert_eq!(health(&list.objects[near]), 75.0);
        assert_eq!(health(&list.objects[far]), 100.0);
        assert_eq!(health(&list.objects[hive]), 100.0);
    });
}

#[test]
fn explosion_damage_is_swallowed_when_the_container_has_no_riders() {
    with_game(|list, ctx| {
        let hive = spawn(list, ctx, b"Hive", [100.0, 100.0, 0.0]);
        let shooter = spawn(list, ctx, b"Rider", [0.0, 0.0, 0.0]);

        let explosion = damage_type("EXPLOSION");
        attempt_damage(list, ctx, hive, &blow(explosion, 25.0, shooter)).unwrap();

        assert_eq!(health(&list.objects[hive]), 100.0);
    });
}

#[test]
fn unpropagated_damage_is_taken_by_the_hive_with_no_riders() {
    with_game(|list, ctx| {
        let hive = spawn(list, ctx, b"Hive", [100.0, 100.0, 0.0]);
        let shooter = spawn(list, ctx, b"Rider", [0.0, 0.0, 0.0]);

        // Retail has no `NORMAL` damage type; `SMALL_ARMS` is likewise not
        // in the propagate mask.
        let small_arms = damage_type("SMALL_ARMS");
        attempt_damage(list, ctx, hive, &blow(small_arms, 25.0, shooter)).unwrap();

        assert_eq!(health(&list.objects[hive]), 75.0);
    });
}

#[test]
fn the_first_entered_rider_of_equal_distances_takes_the_damage() {
    with_game(|list, ctx| {
        let hive = spawn(list, ctx, b"Hive", [100.0, 100.0, 0.0]);
        // The later-entered rider is created first, so its object index is
        // lower. Entry order, not object order, must choose the taker.
        let later = spawn(list, ctx, b"Rider", [10.0, 0.0, 0.0]);
        let earlier = spawn(list, ctx, b"Rider", [-10.0, 0.0, 0.0]);
        let shooter = spawn(list, ctx, b"Rider", [0.0, 0.0, 0.0]);
        contain_in(list, hive, later, 1);
        contain_in(list, hive, earlier, 0);

        let explosion = damage_type("EXPLOSION");
        attempt_damage(list, ctx, hive, &blow(explosion, 25.0, shooter)).unwrap();

        assert_eq!(health(&list.objects[earlier]), 75.0);
        assert_eq!(health(&list.objects[later]), 100.0);
        assert_eq!(health(&list.objects[hive]), 100.0);
    });
}

#[test]
fn a_tunnel_or_cave_hive_has_no_open_contain_riders_to_take_the_damage() {
    with_game(|list, ctx| {
        // Retail's `getClosestRider` walks `m_containList`, but
        // `TunnelContain::addToContainList` and `CaveContain`'s put their
        // riders only on the shared tracker. The tracker's rider is not
        // an open-contain rider.
        let tunnel = spawn(list, ctx, b"TunnelHive", [100.0, 100.0, 0.0]);
        let tunnel_rider = spawn(list, ctx, b"Rider", [10.0, 0.0, 0.0]);
        contain_in(list, tunnel, tunnel_rider, 0);
        ctx.players.players[1]
            .tunnel_system
            .as_mut()
            .expect("a tunnel system")
            .contained
            .push(tunnel_rider);
        let cave = spawn(list, ctx, b"CaveHive", [200.0, 100.0, 0.0]);
        let cave_rider = spawn(list, ctx, b"Rider", [10.0, 0.0, 0.0]);
        contain_in(list, cave, cave_rider, 0);
        let shooter = spawn(list, ctx, b"Rider", [0.0, 0.0, 0.0]);

        let explosion = damage_type("EXPLOSION");
        attempt_damage(list, ctx, tunnel, &blow(explosion, 25.0, shooter)).unwrap();
        attempt_damage(list, ctx, cave, &blow(explosion, 25.0, shooter)).unwrap();

        assert_eq!(health(&list.objects[tunnel_rider]), 100.0);
        assert_eq!(health(&list.objects[tunnel]), 100.0);
        assert_eq!(health(&list.objects[cave_rider]), 100.0);
        assert_eq!(health(&list.objects[cave]), 100.0);
    });
}

#[test]
fn propagate_only_damage_is_taken_by_the_hive_when_the_container_has_no_riders() {
    with_game(|list, ctx| {
        let hive = spawn(list, ctx, b"PropagateOnlyHive", [100.0, 100.0, 0.0]);
        let shooter = spawn(list, ctx, b"Rider", [0.0, 0.0, 0.0]);

        let explosion = damage_type("EXPLOSION");
        attempt_damage(list, ctx, hive, &blow(explosion, 25.0, shooter)).unwrap();

        assert_eq!(health(&list.objects[hive]), 75.0);
    });
}
