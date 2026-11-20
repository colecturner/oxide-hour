//! `WeaponTemplate::dealDamageInternal`'s directional radius damage: with
//! `RadiusDamageAngle` under PI, only victims within that angle of the
//! firer's X axis are hit (reference/ea-Weapon.cpp:1411-1441). The cone
//! applies to the primary victim too; only the affects mask is bypassed for
//! it. The aim delta is the whole circle so the AI fires without turning
//! away from +X, keeping the cone observable.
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
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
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
  Speed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Surfaces = GROUND
End
Weapon SweepGun
  AttackRange = 300.0
  PrimaryDamage = 40.0
  PrimaryDamageRadius = 150.0
  SecondaryDamage = 0.0
  SecondaryDamageRadius = 0.0
  RadiusDamageAngle = 45
  RadiusDamageAffects = ENEMIES
  AcceptableAimDelta = 360
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100000
  ClipSize = 0
End
Object Sweeper
  KindOf = VEHICLE
  VisionRange = 300.0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY SweepGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Bystander
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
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
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[human].default_team.unwrap();
    let theirs = players.players[computer].default_team.unwrap();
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
    f(&mut list, &mut ctx, own, theirs);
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

#[test]
fn a_directional_weapon_hits_only_the_cone_including_its_primary_victim() {
    with_game(|list, ctx, own, theirs| {
        let firer = spawn(list, ctx, b"Sweeper", own, [200.0, 200.0, 0.0]);
        // The firer faces +X. Its primary victim is behind it; another
        // enemy is ahead and a third is 90 degrees off the axis. All are
        // within the 150 primary radius of the primary victim at 100 or
        // 130.
        set_orientation(list, ctx, firer, 0.0).unwrap();
        let behind = spawn(list, ctx, b"Bystander", theirs, [150.0, 200.0, 0.0]);
        let ahead = spawn(list, ctx, b"Bystander", theirs, [250.0, 200.0, 0.0]);
        let side = spawn(list, ctx, b"Bystander", theirs, [200.0, 320.0, 0.0]);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            firer,
            ai_module(list, firer),
            behind,
            1,
            CommandSource::Script,
        )
        .unwrap();
        let weapon = list.objects[firer].weapon_set.weapons[0]
            .as_ref()
            .expect("a loaded weapon");
        let template = ctx.weapons.get(weapon.template).expect("the template");
        // 45 degrees, as `INI::parseAngleReal` stores it.
        assert!(
            (template.radius_damage_angle - std::f32::consts::FRAC_PI_4).abs() < 1e-6,
            "{}",
            template.radius_damage_angle
        );
        let mut fired = false;
        for _ in 0..60 {
            if let Err(error) = update_objects(list, ctx) {
                assert_ne!(
                    error.kind(),
                    std::io::ErrorKind::Unsupported,
                    "a directional radius weapon returned Unsupported: {error}"
                );
                panic!("the frame update failed: {error}");
            }
            if health(list, ahead) < 100.0 {
                fired = true;
                break;
            }
        }
        assert!(fired, "the weapon fired");
        assert_eq!(
            list.objects[firer].orientation, 0.0,
            "the firer kept facing +X"
        );
        // The primary victim is inside the radius but behind the cone, so
        // the cone skips it before the primary victim's mask bypass. The
        // enemy ahead takes the primary damage; the one at 90 degrees is
        // outside a 45 degree half-angle. The firer's own zero direction is
        // outside too.
        assert_eq!(health(list, ahead), 60.0);
        assert_eq!(health(list, behind), 100.0);
        assert_eq!(health(list, side), 100.0);
        assert_eq!(health(list, firer), 100.0);
    });
}

#[test]
fn a_zero_length_direction_is_outside_the_cone() {
    with_game(|list, ctx, own, theirs| {
        let firer = spawn(list, ctx, b"Sweeper", own, [200.0, 200.0, 0.0]);
        set_orientation(list, ctx, firer, 0.0).unwrap();
        let ahead = spawn(list, ctx, b"Bystander", theirs, [250.0, 200.0, 0.0]);
        // An enemy exactly on the firer has a zero direction: `Normalize`
        // leaves it zero, whose dot product is 0, not a NaN that would pass
        // the original's `dot < cos` skip.
        let coincident = spawn(list, ctx, b"Bystander", theirs, [200.0, 200.0, 0.0]);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            firer,
            ai_module(list, firer),
            ahead,
            1,
            CommandSource::Script,
        )
        .unwrap();
        let mut fired = false;
        for _ in 0..60 {
            if let Err(error) = update_objects(list, ctx) {
                assert_ne!(
                    error.kind(),
                    std::io::ErrorKind::Unsupported,
                    "a directional radius weapon returned Unsupported: {error}"
                );
                panic!("the frame update failed: {error}");
            }
            if health(list, ahead) < 100.0 {
                fired = true;
                break;
            }
        }
        assert!(fired, "the weapon fired");
        assert_eq!(health(list, ahead), 60.0);
        assert_eq!(health(list, coincident), 100.0);
    });
}

#[test]
fn a_directional_weapon_uses_the_transform_x_axis() {
    with_game(|list, ctx, own, theirs| {
        let firer = spawn(list, ctx, b"Sweeper", own, [200.0, 200.0, 0.0]);
        // Face +Y. `Matrix3D::Get_X_Vector` is the transform's first
        // column, not its first row: at 90 degrees the row points -Y.
        set_orientation(list, ctx, firer, std::f32::consts::FRAC_PI_2).unwrap();
        let ahead = spawn(list, ctx, b"Bystander", theirs, [200.0, 320.0, 0.0]);
        let behind = spawn(list, ctx, b"Bystander", theirs, [200.0, 180.0, 0.0]);
        let side = spawn(list, ctx, b"Bystander", theirs, [320.0, 260.0, 0.0]);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            firer,
            ai_module(list, firer),
            ahead,
            1,
            CommandSource::Script,
        )
        .unwrap();
        let mut fired = false;
        for _ in 0..60 {
            if let Err(error) = update_objects(list, ctx) {
                assert_ne!(
                    error.kind(),
                    std::io::ErrorKind::Unsupported,
                    "a directional radius weapon returned Unsupported: {error}"
                );
                panic!("the frame update failed: {error}");
            }
            if health(list, ahead) < 100.0 {
                fired = true;
                break;
            }
        }
        assert!(fired, "the weapon fired");
        assert_eq!(health(list, ahead), 60.0);
        assert_eq!(health(list, behind), 100.0);
        assert_eq!(health(list, side), 100.0);
        assert_eq!(health(list, firer), 100.0);
    });
}
