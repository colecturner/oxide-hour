//! The remaining weapon firing paths that used to stop by name.
//!
//! `WeaponTemplate::postProcessLoad` looks up a named `ProjectileObject`;
//! an unset one leaves no template, and a name it cannot find only trips a
//! debug assert, so `fireWeaponTemplate` takes its no-projectile damage
//! path either way (`reference/ea-Weapon.cpp:415-429`, `:1022-1085`).
//! `WeaponTemplate::dealDamageInternal` requires a source (`:1223`) and
//! asks `createAndFireTempWeapon` to load and fire a historic bonus from it
//! (`:1259`, `:1537-1544`); with no live source the bonus cannot fire and
//! the blow only clears the list. Both run through the public firing entry
//! point with stock-shaped values.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::fire_weapon_at_object;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon MissingProjectileGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100000
  ClipSize = 0
  ProjectileObject = NotAThing
End
Weapon HistoricGun
  AttackRange = 300.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 300.0
  DelayBetweenShots = 100000
  ClipSize = 0
  HistoricBonusTime = 1000
  HistoricBonusRadius = 50.0
  HistoricBonusCount = 2
  HistoricBonusWeapon = HistoricBonus
End
Weapon HistoricBonus
  AttackRange = 300.0
  PrimaryDamage = 50.0
  PrimaryDamageRadius = 5.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
End
Object MissingProjectileShooter
  KindOf = VEHICLE
  VisionRange = 300
  WeaponSet
    Weapon = PRIMARY MissingProjectileGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object HistoricShooter
  KindOf = VEHICLE
  VisionRange = 300
  WeaponSet
    Weapon = PRIMARY HistoricGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Target
  KindOf = VEHICLE
  VisionRange = 300
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 5.0
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.global_data.partition_cell_size = 40.0;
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
    f(&mut list, &mut ctx);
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

#[test]
fn a_missing_named_projectile_takes_the_no_projectile_path() {
    with_game(|list, ctx| {
        let own = ctx.players.players[1].default_team.unwrap();
        let enemy = ctx.players.players[0].default_team.unwrap();
        let shooter = spawn(
            list,
            ctx,
            b"MissingProjectileShooter",
            Some(own),
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"Target", Some(enemy), [120.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let objects = list.objects.len();
        fire_weapon_at_object(list, ctx, shooter, 0, target).unwrap();
        // The missing template is no projectile; the 10 damage lands now
        // rather than waiting for one, and nothing was created.
        assert_eq!(body::health(&list.objects[target]), 90.0);
        assert_eq!(list.objects.len(), objects);
    });
}

#[test]
fn a_historic_bonus_with_no_source_does_not_fire() {
    with_game(|list, ctx| {
        // Settle past the global limit so its unsigned expiry keeps blows.
        ctx.minefield.historic_damage_limit = 60;
        for _ in 0..100 {
            frame::update_objects(list, ctx).unwrap();
        }
        let own = ctx.players.players[1].default_team.unwrap();
        let enemy = ctx.players.players[0].default_team.unwrap();
        let first = spawn(
            list,
            ctx,
            b"HistoricShooter",
            Some(own),
            [100.0, 100.0, 0.0],
        );
        let second = spawn(
            list,
            ctx,
            b"HistoricShooter",
            Some(own),
            [110.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"Target", Some(enemy), [200.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // One blow lands from a live source and joins the template's list.
        fire_weapon_at_object(list, ctx, first, 0, target).unwrap();
        for _ in 0..11 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(body::health(&list.objects[target]), 90.0);
        assert_eq!(list.historic_damage.len(), 1);
        assert_eq!(list.historic_damage[0].1.len(), 1);

        // The second shot's source is gone before its delayed damage lands.
        // The bonus is due, but has nothing to fire from: it only clears
        // the list, and the second blow still damages the victim.
        fire_weapon_at_object(list, ctx, second, 0, target).unwrap();
        let second_id = list.objects[second].id;
        destroy_object(list, ctx, second).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(second_id).is_none());
        for _ in 0..10 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert_eq!(body::health(&list.objects[target]), 80.0);
        assert!(list.historic_damage[0].1.is_empty());
    });
}
