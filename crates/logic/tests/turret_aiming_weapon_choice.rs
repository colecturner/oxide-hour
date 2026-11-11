//! `WeaponSet::chooseBestWeaponForTarget` counts a weapon as not ready when
//! the turret carrying its slot is already aiming at the victim
//! (`ea-WeaponSet.cpp:872-874`, `AIUpdateInterface::isWeaponSlotOnTurretAndAimingAtTarget`,
//! `TurretAI::isTryingToAimAtTarget`). With every slot on that turret
//! unready, the most damaging one wins as the backup, even while it
//! reloads. In 00-03-45 Humvee 1237's turret took Quad Cannon 1711 at frame
//! 9428 and retail went on with its reloading missile instead of firing
//! the gun at 9430. Once the turret fires it is no longer aiming, and the
//! ready gun is chosen again.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState, TurretState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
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
Weapon LightGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon HeavyMissile
  AttackRange = 100.0
  PrimaryDamage = 50.0
  DelayBetweenShots = 3000
End
Object GunTower
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY SECONDARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY LightGun
    Weapon = SECONDARY HeavyMissile
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object Target
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// The neutral player and two opposing computer players.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1", "Player_2"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(false));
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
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
    for (a, b) in [(1, 2), (2, 1)] {
        players.players[a]
            .relations
            .insert(b, Relationship::Enemies);
    }
    let own = players.players[1].default_team.unwrap();
    let enemy = players.players[2].default_team.unwrap();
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
    f(&mut list, &mut ctx, own, enemy);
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

fn turret_state(list: &ObjectList, object: usize, module: usize) -> TurretState {
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai.turrets[0].as_ref().expect("a turret").state
}

#[test]
fn a_turret_aiming_at_its_victim_keeps_the_most_damaging_weapon_while_it_reloads() {
    with_game(|list, ctx, own, enemy| {
        let tower = spawn(list, ctx, b"GunTower", own, [200.0, 200.0, 0.0]);
        // Behind the tower, so the turret needs a few frames to turn.
        let target = spawn(list, ctx, b"Target", enemy, [150.0, 200.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, tower).unwrap();
        // The missile reloads for a long while; the gun is ready.
        list.objects[tower].weapon_set.weapons[1]
            .as_mut()
            .expect("a missile")
            .when_we_can_fire_again = 1000;
        ctx.frame = 1;

        ai_attack_object_with_max_shots(
            list,
            ctx,
            tower,
            module,
            target,
            i32::MAX,
            CommandSource::Ai,
        )
        .unwrap();
        assert_eq!(
            list.objects[tower].weapon_set.current, 0,
            "before the turret aims, the ready gun is the choice"
        );
        assert_eq!(turret_state(list, tower, module), TurretState::Aim);

        // While the turret turns towards the victim, both of its slots count
        // as unready and the missile, the more damaging, stays current.
        for frame in 2..=3 {
            ctx.frame = frame;
            update_objects(list, ctx).unwrap();
            assert_eq!(turret_state(list, tower, module), TurretState::Aim);
            assert_eq!(
                list.objects[tower].weapon_set.current, 1,
                "frame {frame}: aiming at the victim, the missile is the backup choice"
            );
        }
        // Firing, the turret no longer aims, so the ready gun is chosen
        // and shoots.
        ctx.frame = 4;
        update_objects(list, ctx).unwrap();
        assert_eq!(turret_state(list, tower, module), TurretState::Fire);
        ctx.frame = 5;
        update_objects(list, ctx).unwrap();
        let gun = list.objects[tower].weapon_set.weapons[0]
            .as_ref()
            .expect("a gun");
        assert_eq!(gun.last_fire_frame, 5);
    });
}
