// A projectile's collisions: `DumbProjectileBehavior::projectileHandleCollision`
// asks its detonation weapon's `shouldProjectileCollideWith` before it
// detonates, so a projectile passes its own launcher and an object its
// collide mask rejects, and its launcher is credited for the damage it
// does when the launcher is still there. A projectile fired by a visible
// payload has no detonation weapon: the original dereferences null, and
// the port stops by name instead of panicking.
// reference/ea-DumbProjectileBehavior.cpp:467-530,
// reference/ea-Weapon.cpp:666-758, reference/ea-DumbProjectileBehavior.h:97.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::ai::chase::ai_attack_position;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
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
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Surfaces = GROUND
End
Weapon ShellGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 5.0
  SecondaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = Shell
  RadiusDamageAffects = ENEMIES
End
Weapon FriendlyShellGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 5.0
  SecondaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = Shell
  ProjectileCollidesWith = ALLIES
  RadiusDamageAffects = ENEMIES ALLIES
End
Object Shell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = DumbProjectileBehavior ModuleTag_Dumb
    FirstHeight = 1.0
    SecondHeight = 1.0
    FirstPercentIndent = 30%
    SecondPercentIndent = 60%
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Attacker
  KindOf = VEHICLE
  VisionRange = 300.0
  WeaponSet
    Weapon = PRIMARY ShellGun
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
Object FriendlyAttacker
  KindOf = VEHICLE
  VisionRange = 300.0
  WeaponSet
    Weapon = PRIMARY FriendlyShellGun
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
Object Rifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20.0
  GeometryHeight = 60.0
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
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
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

/// The live shell made by `producer`, if any.
fn shell(list: &ObjectList, ctx: &NewObjectContext<'_>, producer: ObjectId) -> Option<usize> {
    let shell = template(ctx, b"Shell");
    list.objects
        .iter()
        .position(|o| o.id != INVALID_ID && o.template == shell && o.producer == producer)
}

/// The last damage source recorded by the object's body.
fn last_damage_source(list: &ObjectList, object: usize) -> ObjectId {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::ActiveBody(body) => Some(body.last_damage_source),
            _ => None,
        })
        .expect("a body")
}

fn attack_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    attacker: usize,
    victim: usize,
) {
    ai_attack_object_with_max_shots(
        list,
        ctx,
        attacker,
        ai_module(list, attacker),
        victim,
        i32::MAX,
        CommandSource::Script,
    )
    .unwrap();
}

#[test]
fn a_projectile_passes_a_kind_of_object_its_collide_mask_rejects() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        // The shell's default collide mask is STRUCTURES. The infantry on
        // the straight line to the bunker is an enemy, but not a structure,
        // so the projectile must pass through it and hit its intended
        // victim behind.
        let infantry = spawn(list, ctx, b"Rifleman", theirs, [200.0, 100.0, 0.0]);
        let bunker = spawn(list, ctx, b"Bunker", theirs, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, bunker);

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, list.objects[attacker].id).is_some();
            if health(list, bunker) < 100.0 {
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        assert_eq!(
            health(list, infantry),
            100.0,
            "the infantry is not in the shell's collide mask"
        );
        assert_eq!(
            health(list, bunker),
            90.0,
            "the shell passed the infantry and detonated on its intended victim"
        );
    });
}

#[test]
fn a_projectile_passes_its_own_launcher() {
    with_game(|list, ctx, human, _computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        // The shell starts at the launcher's center and its mask is ALLIES.
        // Without the "never hit your own launcher" rule it detonates there
        // and never reaches the friendly bunker 200 units away.
        let bunker = spawn(list, ctx, b"Bunker", mine, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"FriendlyAttacker", mine, [100.0, 100.0, 0.0]);
        ai_attack_position(
            list,
            ctx,
            attacker,
            ai_module(list, attacker),
            [300.0, 100.0, 0.0],
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, list.objects[attacker].id).is_some();
            if health(list, bunker) < 100.0 {
                break;
            }
        }
        assert!(fired, "the position attack fired a projectile");
        assert_eq!(
            health(list, bunker),
            90.0,
            "the shell left its launcher and hit the allied bunker"
        );
        assert_eq!(
            health(list, attacker),
            100.0,
            "the shell did not detonate on its own launcher"
        );
    });
}

#[test]
fn a_projectile_detonation_is_credited_to_its_launcher() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, bunker);
        let attacker_id = list.objects[attacker].id;

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker_id).is_some();
            if health(list, bunker) < 100.0 {
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        assert_eq!(health(list, bunker), 90.0);
        assert_eq!(
            last_damage_source(list, bunker),
            attacker_id,
            "the damage is the launcher's, as Weapon::dealDamageInternal replaces a projectile's source"
        );
    });
}

#[test]
fn a_projectile_whose_launcher_is_gone_deals_damage_without_a_source() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, bunker);
        let attacker_id = list.objects[attacker].id;

        let mut fired = false;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            fired |= shell(list, ctx, attacker_id).is_some();
            if fired {
                break;
            }
        }
        assert!(fired, "the attack fired a projectile");
        // The projectile keeps the launcher's id; once that object is gone,
        // `findObjectByID` (here `ObjectList::find`) misses and the damage
        // has no source. `launcher_of` still answers the recorded id.
        destroy_object(list, ctx, attacker).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(
            list.find(attacker_id).is_none(),
            "the destroyed launcher left the object list"
        );
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            if health(list, bunker) < 100.0 {
                break;
            }
        }
        assert_eq!(health(list, bunker), 90.0);
        assert_eq!(
            last_damage_source(list, bunker),
            INVALID_ID,
            "the lost launcher is no damage source"
        );
    });
}

#[test]
fn a_projectile_without_a_detonation_weapon_stops_on_an_object_collision() {
    with_game(|list, ctx, human, computer| {
        let mine = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", theirs, [300.0, 100.0, 0.0]);
        let attacker = spawn(list, ctx, b"Attacker", mine, [100.0, 100.0, 0.0]);
        attack_object(list, ctx, attacker, bunker);
        let attacker_id = list.objects[attacker].id;

        let mut shell_object = None;
        for _ in 0..160 {
            update_objects(list, ctx).unwrap();
            if let Some(shell) = shell(list, ctx, attacker_id) {
                shell_object = Some(shell);
                break;
            }
        }
        let shell_object = shell_object.expect("the attack fired a projectile");
        // A visible payload keeps the constructor's null detonation weapon
        // and has no launcher or victim (reference/ea-DeliverPayloadAIUpdate.cpp:874
        // fires through `projectileFireAtObjectOrPosition`, which sets
        // neither). The original dereferences the null template here; the
        // port stops by name instead of panicking.
        let module = list.objects[shell_object]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::DumbProjectile(_)))
            .expect("a dumb projectile");
        let ModuleState::DumbProjectile(state) =
            &mut list.objects[shell_object].modules[module].state
        else {
            unreachable!("a dumb projectile");
        };
        state.detonation_weapon = None;
        state.launcher = INVALID_ID;
        state.victim = INVALID_ID;

        let mut error = None;
        for _ in 0..160 {
            match update_objects(list, ctx) {
                Ok(()) => {}
                Err(e) => {
                    error = Some(e);
                    break;
                }
            }
        }
        let error = error.expect("the null weapon stops on the bunker collision");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert!(
            error
                .to_string()
                .contains("a projectile collision with no detonation weapon"),
            "{error}"
        );
        assert_eq!(health(list, bunker), 100.0, "the shell did not detonate");
    });
}
