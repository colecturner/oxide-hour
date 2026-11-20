//! `WeaponSet::getAbleToUseWeaponAgainstTarget` skips a hero's
//! `DAMAGE_KILLPILOT` weapon only while `m_curWeapon` is the primary
//! (`reference/ea-WeaponSet.cpp:729-733`, "Surgical fix so Jarmen Kell
//! doesn't get a targeting cursor on enemy vehicles unless he is in snipe
//! mode"). In snipe mode the kill-pilot weapon is current and counts. A
//! locked current weapon is the only one checked (`ea-WeaponSet.cpp:706`).
//! In 18-13-02 at frame 12198, Jarmen Kell 2270, sniping a Scorpion, lost
//! his attack path; his aim state's `cannotPossiblyAttackObject` passed in
//! retail and he went on attacking, where the port skipped the kill-pilot
//! weapon and ended the attack.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::mood;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::CommandSource;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::WeaponLock;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Armor TankArmor
  Armor = Default 100%
  Armor = SMALL_ARMS 0%
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DamageType = SMALL_ARMS
  DelayBetweenShots = 1
  ClipSize = 1
  AutoReloadsClip = Yes
  DeathType = NORMAL
End
Weapon Snipe
  AttackRange = 100.0
  PrimaryDamage = 1.0
  DamageType = KILL_PILOT
  DelayBetweenShots = 1
  ClipSize = 1
  AutoReloadsClip = Yes
  DeathType = NORMAL
End
Weapon Cannon
  AttackRange = 100.0
  PrimaryDamage = 50.0
  DamageType = ARMOR_PIERCING
  DelayBetweenShots = 1
  ClipSize = 1
  AutoReloadsClip = Yes
  DeathType = NORMAL
End
Object Hero
  KindOf = INFANTRY HERO
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Rifle
    Weapon = SECONDARY Snipe
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Gunner
  KindOf = VEHICLE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Cannon
    Weapon = SECONDARY Rifle
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
End
Object Tank
  KindOf = VEHICLE
  ArmorSet
    Armor = TankArmor
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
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
    let own = players.players[1].default_team.unwrap();
    let theirs = players.players[0].default_team.unwrap();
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
    f(&mut list, &mut ctx, own, theirs);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn able(list: &ObjectList, ctx: &NewObjectContext<'_>, source: usize, victim: usize) -> bool {
    mood::is_able_to_attack_specific_object(list, ctx, source, victim, CommandSource::Ai).unwrap()
}

#[test]
fn a_heros_kill_pilot_weapon_counts_in_snipe_mode() {
    with_game(|list, ctx, own, theirs| {
        let hero = spawn(list, ctx, b"Hero", [100.0, 100.0, 0.0], own);
        let tank = spawn(list, ctx, b"Tank", [150.0, 100.0, 0.0], theirs);
        assert_eq!(list.objects[hero].weapon_set.current, 0);
        assert!(
            !able(list, ctx, hero, tank),
            "the rifle does no damage to the tank, and with the primary current \
             the kill-pilot weapon is skipped"
        );
        list.objects[hero].weapon_set.current = 1;
        assert!(
            able(list, ctx, hero, tank),
            "in snipe mode the current kill-pilot weapon can attack the tank"
        );
    });
}

#[test]
fn a_locked_weapon_is_the_only_one_checked() {
    with_game(|list, ctx, own, theirs| {
        let gunner = spawn(list, ctx, b"Gunner", [100.0, 100.0, 0.0], own);
        let tank = spawn(list, ctx, b"Tank", [150.0, 100.0, 0.0], theirs);
        list.objects[gunner].weapon_set.current = 1;
        assert!(
            able(list, ctx, gunner, tank),
            "unlocked, every slot is checked, and the cannon hurts the tank"
        );
        list.objects[gunner].weapon_set.lock = WeaponLock::Temporarily;
        assert!(
            !able(list, ctx, gunner, tank),
            "locked on the rifle, which does no damage, the attack is not possible"
        );
    });
}
