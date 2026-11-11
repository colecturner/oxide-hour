// `MissileAIUpdate`'s garrison branch: a missile with
// `GarrisonHitKillCount` that hits a garrison kills that many eligible
// riders, in contained order, without detonating; with no eligible rider it
// detonates as usual. The values follow the retail DragonFlame/Toxin stream
// missiles (no lock distance, so the collision branch is the one that runs).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Surfaces = GROUND
End
Locomotor Rocket
  Surfaces = AIR
  Speed = 150
  Acceleration = 600
  TurnRate = 360
  MaxThrustAngle = 45
  Appearance = THRUST
End
Weapon GarrisonMissileGunTwo
  AttackRange = 300.0
  PrimaryDamage = 100.0
  PrimaryDamageRadius = 80.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = GarrisonMissileTwo
  RadiusDamageAffects = ENEMIES
End
Weapon GarrisonMissileGunOne
  AttackRange = 300.0
  PrimaryDamage = 100.0
  PrimaryDamageRadius = 80.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = GarrisonMissileOne
  RadiusDamageAffects = ENEMIES
End
Object GarrisonMissileTwo
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = MissileAIUpdate ModuleTag_AI
    TryToFollowTarget = Yes
    FuelLifetime = 350
    IgnitionDelay = 0
    InitialVelocity = 120
    DistanceToTravelBeforeTurning = 2
    DistanceToTargetForLock = 0
    GarrisonHitKillRequiredKindOf = INFANTRY
    GarrisonHitKillForbiddenKindOf = VEHICLE
    GarrisonHitKillCount = 2
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rocket
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Object GarrisonMissileOne
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = MissileAIUpdate ModuleTag_AI
    TryToFollowTarget = Yes
    FuelLifetime = 350
    IgnitionDelay = 0
    InitialVelocity = 120
    DistanceToTravelBeforeTurning = 2
    DistanceToTargetForLock = 0
    GarrisonHitKillRequiredKindOf = INFANTRY
    GarrisonHitKillForbiddenKindOf = VEHICLE
    GarrisonHitKillCount = 1
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rocket
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 5
    AllowInsideKindOf = INFANTRY VEHICLE
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 40.0
  GeometryHeight = 60.0
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  ExperienceValue = 25 0 0 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object Humvee
  KindOf = VEHICLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6.0
  GeometryHeight = 8.0
End
Object GarrisonTankTwo
  KindOf = VEHICLE
  VisionRange = 300.0
  WeaponSet
    Weapon = PRIMARY GarrisonMissileGunTwo
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
Object GarrisonTankOne
  KindOf = VEHICLE
  VisionRange = 300.0
  WeaponSet
    Weapon = PRIMARY GarrisonMissileGunOne
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
End
";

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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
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
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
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

/// Put a rider in the garrison without waiting for an entry order; entry
/// itself is covered elsewhere. The shot and collision below are real.
fn garrison(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, bunker: usize, rider: usize) {
    let module = list.objects[bunker]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
        .expect("a garrison");
    if let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state {
        state.contain.contained.push(rider);
    }
    list.objects[rider].contained_by = Some(bunker);
    list.objects[rider].contained_by_frame = ctx.frame;
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI")
}

fn health(list: &ObjectList, object: usize) -> f32 {
    body::health(&list.objects[object])
}

/// The live missile of this shot, if it has not reached the destroy list.
fn missile(list: &ObjectList, ctx: &NewObjectContext<'_>, attacker: usize) -> Option<usize> {
    let two = template(ctx, b"GarrisonMissileTwo");
    let one = template(ctx, b"GarrisonMissileOne");
    list.objects.iter().position(|o| {
        o.id != INVALID_ID
            && (o.template == two || o.template == one)
            && o.producer == list.objects[attacker].id
    })
}

fn fire(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, attacker: usize, bunker: usize) {
    ai_attack_object_with_max_shots(
        list,
        ctx,
        attacker,
        ai_module(list, attacker),
        bunker,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
}

#[test]
fn a_missile_garrison_hit_kill_two_kills_the_first_two_eligible_riders_without_detonating() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [250.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"Rifleman", theirs, [250.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", theirs, [250.0, 100.0, 0.0]);
        let vehicle = spawn(list, ctx, b"Humvee", theirs, [250.0, 100.0, 0.0]);
        for rider in [first, second, vehicle] {
            garrison(list, ctx, bunker, rider);
        }
        let attacker = spawn(list, ctx, b"GarrisonTankTwo", mine, [100.0, 100.0, 0.0]);
        fire(list, ctx, attacker, bunker);

        let mut saw_missile = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            saw_missile |= missile(list, ctx, attacker).is_some();
        }
        assert!(saw_missile, "the attack fired a missile");
        assert!(
            list.objects[first].effectively_dead,
            "the first eligible rider is killed"
        );
        assert!(
            list.objects[second].effectively_dead,
            "the second eligible rider fills the count"
        );
        assert!(
            !list.objects[vehicle].effectively_dead,
            "the forbidden vehicle is skipped"
        );
        // The missile left without detonating: the building is untouched.
        // The launcher was scored for both kills.
        assert_eq!(health(list, bunker), 1000.0);
        assert!(missile(list, ctx, attacker).is_none());
        // REAL_TO_INT_CEIL adds 0x3F7FFFFF and truncates (ea-BaseType.h:222-243), so each whole award n > 0 becomes n + 1 (two kills of 25).
        assert_eq!(ctx.players.players[human].skill_points, 52);
    });
}

#[test]
fn a_missile_garrison_hit_kill_one_kills_only_the_first_eligible_rider() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [250.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"Rifleman", theirs, [250.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", theirs, [250.0, 100.0, 0.0]);
        let vehicle = spawn(list, ctx, b"Humvee", theirs, [250.0, 100.0, 0.0]);
        for rider in [first, second, vehicle] {
            garrison(list, ctx, bunker, rider);
        }
        let attacker = spawn(list, ctx, b"GarrisonTankOne", mine, [100.0, 100.0, 0.0]);
        fire(list, ctx, attacker, bunker);

        let mut saw_missile = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            saw_missile |= missile(list, ctx, attacker).is_some();
        }
        assert!(saw_missile, "the attack fired a missile");
        assert!(
            list.objects[first].effectively_dead,
            "the first eligible rider is killed"
        );
        assert!(
            !list.objects[second].effectively_dead,
            "the count stops before the next eligible rider"
        );
        assert!(
            !list.objects[vehicle].effectively_dead,
            "the forbidden vehicle is skipped"
        );
        assert_eq!(health(list, bunker), 1000.0);
        assert!(missile(list, ctx, attacker).is_none());
        // REAL_TO_INT_CEIL adds 0x3F7FFFFF and truncates (ea-BaseType.h:222-243), so each whole award n > 0 becomes n + 1.
        assert_eq!(ctx.players.players[human].skill_points, 26);
    });
}

#[test]
fn a_missile_garrison_hit_kill_with_no_eligible_rider_detonates_normally() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [250.0, 100.0, 0.0]);
        let vehicle = spawn(list, ctx, b"Humvee", theirs, [250.0, 100.0, 0.0]);
        garrison(list, ctx, bunker, vehicle);
        let attacker = spawn(list, ctx, b"GarrisonTankTwo", mine, [100.0, 100.0, 0.0]);
        fire(list, ctx, attacker, bunker);

        let mut saw_missile = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            saw_missile |= missile(list, ctx, attacker).is_some();
        }
        assert!(saw_missile, "the attack fired a missile");
        assert!(
            health(list, bunker) < 1000.0,
            "the missile detonated on the building"
        );
        assert!(missile(list, ctx, attacker).is_none());
        assert_eq!(
            ctx.players.players[human].skill_points, 0,
            "no rider was cleared or scored"
        );
    });
}

#[test]
fn a_decoyed_missile_detonates_without_damage() {
    // A missile diverted to countermeasures sets `m_noDamage`, and `detonate`
    // passes `!m_noDamage` as `inflictDamage`, which skips
    // `dealDamageInternal` (`ea-MissileAIUpdate.cpp:395, 668`,
    // `ea-Weapon.cpp:1052-1087`).
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [250.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"GarrisonTankTwo", mine, [100.0, 100.0, 0.0]);
        fire(list, ctx, attacker, bunker);

        let mut decoyed = false;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            if let Some(m) = missile(list, ctx, attacker) {
                let module = ai_module(list, m);
                if let ModuleState::Ai(ai) = &mut list.objects[m].modules[module].state {
                    ai.missile.as_mut().expect("a missile").no_damage = true;
                    decoyed = true;
                }
            }
        }
        assert!(decoyed, "the attack fired a missile");
        assert!(
            missile(list, ctx, attacker).is_none(),
            "the missile detonated"
        );
        assert_eq!(health(list, bunker), 1000.0);
    });
}
