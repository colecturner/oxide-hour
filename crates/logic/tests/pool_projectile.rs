// `DumbProjectileBehavior`'s garrison branch: a projectile with
// `GarrisonHitKillCount` that hits a garrison kills that many eligible
// riders, in contained order, without detonating; an immune garrison makes
// it detonate as usual.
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
Weapon FlashGun
  AttackRange = 300.0
  PrimaryDamage = 100.0
  PrimaryDamageRadius = 80.0
  SecondaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 300.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = FlashShell
  RadiusDamageAffects = ENEMIES
End
Weapon MaskGun
  AttackRange = 300.0
  PrimaryDamage = 100.0
  PrimaryDamageRadius = 80.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 300.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = MaskShell
  RadiusDamageAffects = ENEMIES
End
Object FlashShell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = DumbProjectileBehavior ModuleTag_Dumb
    GarrisonHitKillCount = 1
    FirstHeight = 60.0
    SecondHeight = 60.0
    FirstPercentIndent = 30%
    SecondPercentIndent = 60%
    OrientToFlightPath = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object MaskShell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = DumbProjectileBehavior ModuleTag_Dumb
    GarrisonHitKillCount = 2
    GarrisonHitKillRequiredKindOf = INFANTRY
    GarrisonHitKillForbiddenKindOf = VEHICLE
    FirstHeight = 60.0
    SecondHeight = 60.0
    FirstPercentIndent = 30%
    SecondPercentIndent = 60%
    OrientToFlightPath = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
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
Object HardenedBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 5
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
    ImmuneToClearBuildingAttacks = Yes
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
Object TankRider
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
Object Attacker
  KindOf = VEHICLE
  VisionRange = 300.0
  WeaponSet
    Weapon = PRIMARY FlashGun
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
Object MaskAttacker
  KindOf = VEHICLE
  VisionRange = 300.0
  WeaponSet
    Weapon = PRIMARY MaskGun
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

/// The live projectile of this shot, if it has not reached the destroy list.
fn shell(list: &ObjectList, ctx: &NewObjectContext<'_>, attacker: usize) -> Option<usize> {
    let flash = template(ctx, b"FlashShell");
    let mask = template(ctx, b"MaskShell");
    list.objects.iter().position(|o| {
        o.id != INVALID_ID
            && (o.template == flash || o.template == mask)
            && o.producer == list.objects[attacker].id
    })
}

#[test]
fn a_garrison_hit_kill_projectile_kills_only_eligible_riders_without_detonating() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [250.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"Rifleman", theirs, [250.0, 100.0, 0.0]);
        let vehicle = spawn(list, ctx, b"TankRider", theirs, [250.0, 100.0, 0.0]);
        let last = spawn(list, ctx, b"Rifleman", theirs, [250.0, 100.0, 0.0]);
        let survivor = spawn(list, ctx, b"Rifleman", theirs, [250.0, 100.0, 0.0]);
        // Contained order: an eligible one, a forbidden one, then two more
        // eligible ones. Count 2 must take the first eligible in order and
        // stop, leaving the last eligible alive.
        for rider in [first, vehicle, last, survivor] {
            garrison(list, ctx, bunker, rider);
        }
        let attacker = spawn(list, ctx, b"MaskAttacker", mine, [100.0, 100.0, 0.0]);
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

        let mut saw_shell = false;
        for _ in 0..90 {
            update_objects(list, ctx).unwrap();
            saw_shell |= shell(list, ctx, attacker).is_some();
            if list.objects[first].effectively_dead {
                break;
            }
        }
        assert!(saw_shell, "the attack fired a projectile");
        assert!(
            list.objects[first].effectively_dead,
            "the first eligible rider is killed"
        );
        assert!(
            !list.objects[vehicle].effectively_dead,
            "the forbidden vehicle is skipped"
        );
        assert!(
            list.objects[last].effectively_dead,
            "the next eligible rider fills the count"
        );
        assert!(
            !list.objects[survivor].effectively_dead,
            "the count stops before later eligible riders"
        );
        // Two riders were killed and the projectile left without detonating:
        // the building is untouched. The launcher was scored for the kills.
        assert_eq!(health(list, bunker), 1000.0);
        assert!(shell(list, ctx, attacker).is_none());
        assert_eq!(
            // REAL_TO_INT_CEIL adds 0x3F7FFFFF and truncates (ea-BaseType.h:222-243), so each whole award n > 0 becomes n + 1 (two kills of 25).
            ctx.players.players[human].skill_points,
            52,
            "both kills were credited to the launcher"
        );
    });
}

#[test]
fn an_immune_garrison_makes_the_projectile_detonate_instead() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"HardenedBunker", theirs, [250.0, 100.0, 0.0]);
        // An ally of the firer, so the detonation's ENEMIES-only blast does
        // not itself kill the rider; only the clearance branch could.
        let rider = spawn(list, ctx, b"Rifleman", mine, [250.0, 100.0, 0.0]);
        garrison(list, ctx, bunker, rider);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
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

        let mut fired = false;
        let mut hit = false;
        for _ in 0..90 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker).is_some();
            if health(list, bunker) < 1000.0 {
                hit = true;
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        assert!(hit, "the immune garrison took the detonation's damage");
        assert!(
            !list.objects[rider].effectively_dead,
            "no rider was cleared"
        );
    });
}
