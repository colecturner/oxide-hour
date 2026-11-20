//! `WeaponSet::chooseBestWeaponForTarget` prefers a slot whose
//! `PreferredAgainst` mask the victim matches with
//! `isKindOfMulti(preferredAgainst, KINDOFMASK_NONE)`, which is
//! `BitFlags::testSetAndClear` and needs every bit of the mask
//! (`ea-WeaponSet.cpp:893-904`, `ea-BitFlags.h:247-261`). The Comanche's
//! `VEHICLE STRUCTURE` missile is preferred against nothing, so while it
//! reloads the ready cannon fires at a vehicle; a `VEHICLE` mask alone
//! keeps the reloading missile.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::CommandSource;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Cannon
  AttackRange = 200.0
  PrimaryDamage = 3.0
  DelayBetweenShots = 100
End
Weapon Missile
  AttackRange = 200.0
  PrimaryDamage = 50.0
  DelayBetweenShots = 2000
End
Object Gunship
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  VisionRange = 400.0
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Cannon
    PreferredAgainst = PRIMARY INFANTRY
    Weapon = SECONDARY Missile
    PreferredAgainst = SECONDARY VEHICLE STRUCTURE
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Striker
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  VisionRange = 400.0
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Cannon
    Weapon = SECONDARY Missile
    PreferredAgainst = SECONDARY VEHICLE
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Buggy
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and a computer-controlled `Player_1`,
/// both America.
fn new_game() -> Game {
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
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    players.players[1].player_type = PlayerType::Computer;
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Option<usize>, Option<usize>),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.alert_range_modifier = 1.0;
    let height_map = WorldHeightMap {
        width: 81,
        height: 41,
        data: vec![0; 81 * 41],
        boundaries: vec![(80, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team;
    let theirs = players.players[0].default_team;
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
    f(&mut list, &mut ctx, own, theirs);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    oxide_hour_logic::partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// The current weapon slot of the attacker on each of `frames` frames of
/// an attack on a vehicle in range, after the missile has fired.
/// Choosing the cannon would fire it at once: it is ready.
fn slots_after_missile(name: &[u8], frames: usize) -> Vec<usize> {
    let mut slots = Vec::new();
    with_game(|list, ctx, own, theirs| {
        let unit = spawn(list, ctx, name, own, [100.0, 200.0, 0.0]);
        let victim = spawn(list, ctx, b"Buggy", theirs, [180.0, 200.0, 0.0]);
        step(list, ctx);
        let module = pathfind::ai_module(list, unit).expect("an AI module");
        ai_attack_object_with_max_shots(
            list,
            ctx,
            unit,
            module,
            victim,
            i32::MAX,
            CommandSource::Ai,
        )
        .unwrap();
        let mut fired = false;
        for _ in 0..200 {
            ctx.frame += 1;
            step(list, ctx);
            let set = &list.objects[unit].weapon_set;
            if !fired {
                fired = set.weapons[1]
                    .as_ref()
                    .is_some_and(|w| w.last_fire_frame != 0);
                continue;
            }
            slots.push(set.current);
            if slots.len() == frames {
                break;
            }
        }
        assert!(fired, "the missile, the most damage, fires first");
    });
    slots
}

#[test]
fn a_mask_the_vehicle_only_partly_matches_lets_the_ready_cannon_fire() {
    let slots = slots_after_missile(b"Gunship", 30);
    // The ready cannon is chosen and fires; while both reload, the
    // missile is the best unready backup, as the original's comment on
    // the tank with a slow missile and a fast gun describes.
    assert_eq!(slots[0], 0, "the ready cannon is chosen: {slots:?}");
    assert!(
        slots.contains(&1),
        "the reloading missile is the backup choice: {slots:?}"
    );
}

#[test]
fn a_mask_the_vehicle_fully_matches_keeps_the_reloading_missile() {
    let slots = slots_after_missile(b"Striker", 30);
    assert!(!slots.is_empty());
    assert!(
        slots.iter().all(|&slot| slot == 1),
        "a preferred weapon is kept while it merely reloads: {slots:?}"
    );
}
