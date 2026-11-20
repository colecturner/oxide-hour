//! `AIAttackFireWeaponState::update` sets the firing condition before either
//! kind of shot, "for FX to work correctly" (`AIStates.cpp:5276-5277`), so a
//! shot at a position launches from the firing state's launch bone
//! (`W3DModelDraw::getProjectileLaunchOffset` finds the state from the
//! drawable's current condition). The port's turretless position shot fired
//! in the art state between shots, as a Toxin tunnel defender's rocket in
//! Golden did, from its idle animation's muzzle instead of its attack one's.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::art::ArtLibrary;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::CommandSource;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::cell::RefCell;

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
Weapon RocketGun
  AttackRange = 200.0
  PrimaryDamage = 10.0
  WeaponSpeed = 150.0
  DelayBetweenShots = 100000
  ProjectileObject = Rocket
End
Object Rocket
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1.0
  End
  Behavior = MissileAIUpdate ModuleTag_AI
    TryToFollowTarget = No
    FuelLifetime = 350
    IgnitionDelay = 1000
    InitialVelocity = 0
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rocket
  Geometry = Sphere
  GeometryMajorRadius = 1.0
End
Object Defender
  KindOf = INFANTRY
  Scale = 1.0
  VisionRange = 300
  Draw = W3DModelDraw ModuleTag_01
    DefaultConditionState
      Model = STANDING
      WeaponLaunchBone = PRIMARY Muzzle
    End
    ConditionState = FIRING_A
      Model = AIMING
    End
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY RocketGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 6
End
";

/// Each state's model has its muzzle in a different place.
const STANDING_MUZZLE: [f32; 3] = [2.0, 0.0, 4.0];
const AIMING_MUZZLE: [f32; 3] = [9.0, 0.0, 12.0];

fn w3d(model: &str, bones: &[(&str, [f32; 3])]) -> Vec<u8> {
    fn chunk(id: u32, sub: bool, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_le_bytes().to_vec();
        out.extend((data.len() as u32 | if sub { 0x8000_0000 } else { 0 }).to_le_bytes());
        out.extend(data);
        out
    }
    fn name(s: &str, len: usize) -> Vec<u8> {
        let mut out = s.as_bytes().to_vec();
        out.resize(len, 0);
        out
    }
    let floats = |v: &[f32]| v.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<u8>>();
    let pivot = |n: &str, parent: u32, t: [f32; 3]| {
        let mut out = name(n, 16);
        out.extend(parent.to_le_bytes());
        out.extend(floats(&t));
        out.extend(floats(&[0.0; 3]));
        out.extend(floats(&[0.0, 0.0, 0.0, 1.0]));
        out
    };
    let mut pivots = vec![pivot("ROOTTRANSFORM", u32::MAX, [0.0; 3])];
    for &(n, t) in bones {
        pivots.push(pivot(n, 0, t));
    }
    let mut header = (4u32 << 16).to_le_bytes().to_vec();
    header.extend(name(model, 16));
    header.extend((pivots.len() as u32).to_le_bytes());
    header.extend(floats(&[0.0; 3]));
    let mut tree = chunk(0x101, false, &header);
    tree.extend(chunk(0x102, false, &pivots.concat()));
    let mut file = chunk(0x100, true, &tree);
    let mut header = (1u32 << 16).to_le_bytes().to_vec();
    header.extend(0u32.to_le_bytes());
    header.extend(name(model, 16));
    header.extend(name(model, 16));
    file.extend(chunk(0x700, true, &chunk(0x701, false, &header)));
    file
}

fn art() -> RefCell<ArtLibrary> {
    let standing = w3d("STANDING", &[("MUZZLE", STANDING_MUZZLE)]);
    let aiming = w3d("AIMING", &[("MUZZLE", AIMING_MUZZLE)]);
    RefCell::new(ArtLibrary::new(move |name| {
        Ok(if name.eq_ignore_ascii_case(b"Art\\W3D\\STANDING.w3d") {
            Some(standing.clone())
        } else if name.eq_ignore_ascii_case(b"Art\\W3D\\AIMING.w3d") {
            Some(aiming.clone())
        } else {
            None
        })
    }))
}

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
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    let art = art();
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
    let team = players.players[1].default_team.unwrap();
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
        art: Some(&art),
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, team);
}

#[test]
fn a_position_shot_launches_from_the_firing_states_muzzle() {
    with_game(|list, ctx, team| {
        let template = ctx.things.find_index(b"Defender").unwrap();
        let defender = new_object(list, ctx, template, Some(team), 0).unwrap();
        let at = [100.0, 100.0, 0.0];
        set_position(list, ctx, defender, at).unwrap();
        let module = pathfind::ai_module(list, defender).unwrap();
        // Straight ahead along the defender's facing (+x), in range.
        ai_attack_position(
            list,
            ctx,
            defender,
            module,
            [160.0, 100.0, 0.0],
            1,
            CommandSource::Script,
        )
        .unwrap();
        let rocket = ctx.things.find_index(b"Rocket").unwrap();
        let mut launched = None;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            launched = list.objects.iter().position(|o| o.template == rocket);
            if launched.is_some() {
                break;
            }
        }
        let rocket = launched.expect("the defender never fired");
        let got = list.objects[rocket].position;
        let expected = [
            at[0] + AIMING_MUZZLE[0],
            at[1] + AIMING_MUZZLE[1],
            AIMING_MUZZLE[2],
        ];
        for c in 0..3 {
            assert!(
                (got[c] - expected[c]).abs() < 1.0,
                "the rocket left from {got:?}, not the aiming muzzle {expected:?}"
            );
        }
    });
}
