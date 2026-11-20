// `Object::initObject` loads the weapon set the flags select at creation
// (`reference/ea-Object.cpp:519-593`), and `Object::setWeaponSetFlag` /
// `clearWeaponSetFlag` reload it at once (`reference/ea-Object.cpp:3054-3073`,
// `reference/ea-WeaponSet.cpp:299-346`). Before this ported timing, objects
// created by a replay had no weapons for `Object::crc` to hash.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{LoadType, XferCrc};
use oxide_hour_logic::art::object_crc::crc_object_with_debug;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::logic_crc::CrcDebug;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    clear_weapon_set_flag, new_object, set_position, set_weapon_set_flag, NewObjectContext,
    ObjectList,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::WeaponLock;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `WEAPONSET_VETERAN`.
const WEAPONSET_VETERAN: u32 = 1 << 0;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Stride
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Weapon BaseRifle
  AttackRange = 100.0
  PrimaryDamage = 1.0
  ClipSize = 5
  ClipReloadTime = 1000
End
Weapon SecondaryRifle
  AttackRange = 50.0
  PrimaryDamage = 1.0
  ClipSize = 2
  ClipReloadTime = 500
End
Weapon VeteranRifle
  AttackRange = 200.0
  PrimaryDamage = 2.0
  ClipSize = 3
  ClipReloadTime = 500
End
Object Rifleman
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BaseRifle
    Weapon = SECONDARY SecondaryRifle
  End
  WeaponSet
    Conditions = VETERAN
    Weapon = PRIMARY VeteranRifle
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Cleaner
  Behavior = CleanupHazardUpdate ModuleTag_Cleanup
    WeaponSlot = PRIMARY
    ScanRate = 100
    ScanRange = 250
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BaseRifle
  End
  WeaponSet
    Conditions = VETERAN
    Weapon = PRIMARY VeteranRifle
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object SharedLock
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BaseRifle
    Weapon = SECONDARY SecondaryRifle
  End
  WeaponSet
    Conditions = VETERAN
    Weapon = PRIMARY VeteranRifle
    Weapon = SECONDARY SecondaryRifle
    WeaponLockSharedAcrossSets = Yes
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Bare
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    let team = players.players[1].default_team.unwrap();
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
    f(&mut list, &mut ctx, team);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
    object
}

fn weapon_name(
    ctx: &NewObjectContext<'_>,
    object: &oxide_hour_logic::object::Object,
    slot: usize,
) -> Vec<u8> {
    let weapon = object.weapon_set.weapons[slot]
        .as_ref()
        .expect("a loaded weapon");
    ctx.weapons
        .get(weapon.template)
        .expect("a template")
        .name
        .clone()
}

#[test]
fn creation_loads_the_default_weapon_set_at_once() {
    with_game(|list, ctx, team| {
        ctx.frame = 37;
        let object = spawn(list, ctx, b"Rifleman", team);
        let set = &list.objects[object].weapon_set;
        assert!(set.made, "initObject loaded the weapon set");
        assert_eq!(set.set, Some(0), "the None-conditions set");
        assert_eq!(set.current, 0);
        assert_eq!(
            weapon_name(ctx, &list.objects[object], 0),
            b"BaseRifle".to_vec()
        );
        assert_eq!(
            weapon_name(ctx, &list.objects[object], 1),
            b"SecondaryRifle".to_vec()
        );
        let primary = set.weapons[0].as_ref().expect("a primary weapon");
        assert_eq!(primary.ammo_in_clip, 5, "loadAmmoNow filled the clip");
        assert_eq!(
            primary.when_we_can_fire_again, 37,
            "loadAmmoNow starts the clock at the creation frame"
        );
        assert_eq!(primary.when_last_reload_started, 37);
        assert_eq!(primary.num_shots_for_cur_barrel, 1);
    });
}

#[test]
fn creation_uses_the_weapon_set_flags_on_create_modules_set() {
    with_game(|list, ctx, team| {
        // CleanupHazardUpdate::onObjectCreated sets WEAPONSET_VETERAN, so
        // initObject's final update must load the veteran set, not the
        // default one the constructor's flags first selected.
        let object = spawn(list, ctx, b"Cleaner", team);
        assert_eq!(list.objects[object].weapon_set_flags, WEAPONSET_VETERAN);
        let set = &list.objects[object].weapon_set;
        assert_eq!(set.set, Some(1), "the veteran set");
        assert_eq!(
            weapon_name(ctx, &list.objects[object], 0),
            b"VeteranRifle".to_vec()
        );
        assert_eq!(set.weapons[0].as_ref().unwrap().ammo_in_clip, 3);
    });
}

#[test]
fn setting_and_clearing_a_weapon_set_flag_reloads_immediately() {
    with_game(|list, ctx, team| {
        let object = spawn(list, ctx, b"Rifleman", team);
        assert_eq!(list.objects[object].weapon_set.set, Some(0));

        ctx.frame = 50;
        set_weapon_set_flag(list, ctx, object, WEAPONSET_VETERAN);
        let set = &list.objects[object].weapon_set;
        assert_eq!(set.set, Some(1), "the veteran set loaded at once");
        assert_eq!(set.current, 0);
        assert_eq!(
            weapon_name(ctx, &list.objects[object], 0),
            b"VeteranRifle".to_vec()
        );
        assert_eq!(
            set.weapons[0].as_ref().unwrap().when_we_can_fire_again,
            50,
            "the new set's clip starts at the change frame"
        );
        assert!(
            set.weapons[1].is_none(),
            "the veteran set has no secondary weapon"
        );

        clear_weapon_set_flag(list, ctx, object, WEAPONSET_VETERAN);
        let set = &list.objects[object].weapon_set;
        assert_eq!(set.set, Some(0), "the default set loaded at once");
        assert_eq!(
            weapon_name(ctx, &list.objects[object], 0),
            b"BaseRifle".to_vec()
        );
        assert_eq!(
            weapon_name(ctx, &list.objects[object], 1),
            b"SecondaryRifle".to_vec()
        );
    });
}

#[test]
fn a_shared_weapon_lock_survives_a_weapon_set_change() {
    with_game(|list, ctx, team| {
        let object = spawn(list, ctx, b"SharedLock", team);
        let set = &mut list.objects[object].weapon_set;
        set.lock = WeaponLock::Temporarily;
        set.current = 1;

        set_weapon_set_flag(list, ctx, object, WEAPONSET_VETERAN);
        let set = &list.objects[object].weapon_set;
        assert_eq!(set.set, Some(1));
        assert_eq!(
            set.lock,
            WeaponLock::Temporarily,
            "the new set shares locks across sets"
        );
        assert_eq!(set.current, 1, "the locked slot stays current");

        // The default set does not share locks: changing back releases the
        // lock and returns to the primary weapon.
        clear_weapon_set_flag(list, ctx, object, WEAPONSET_VETERAN);
        let set = &list.objects[object].weapon_set;
        assert_eq!(set.set, Some(0));
        assert_eq!(set.lock, WeaponLock::NotLocked);
        assert_eq!(set.current, 0);
    });
}

#[test]
fn a_template_with_no_weapon_sets_loads_nothing() {
    with_game(|list, ctx, team| {
        let object = spawn(list, ctx, b"Bare", team);
        let set = &list.objects[object].weapon_set;
        assert!(!set.made, "no set was ever selected");
        assert_eq!(set.set, None);
        assert!(set.weapons.iter().all(Option::is_none));
    });
}

#[test]
fn game_data_reads_the_group_move_click_to_gather_area_factor() {
    let mut data = GameData::default();
    data.load_ini(
        b"GameData\n  GroupMoveClickToGatherAreaFactor = 0.5\nEnd\n",
        LoadType::Overwrite,
        None,
    )
    .unwrap();
    assert_eq!(
        data.global_data.group_move_click_to_gather_factor, 0.5,
        "the stock GameData.ini value"
    );
}

#[test]
fn the_object_crc_lists_the_created_weapons() {
    with_game(|list, ctx, team| {
        let object = spawn(list, ctx, b"Rifleman", team);
        let mut crc = XferCrc::new();
        let mut debug = CrcDebug::new(0);
        crc_object_with_debug(
            &list.objects[object],
            ctx.weapons,
            &mut crc,
            None,
            Some(&mut debug),
        );
        let weapons: Vec<&String> = debug
            .lines
            .iter()
            .filter(|line| line.starts_with("CRC of weapon "))
            .collect();
        assert_eq!(weapons.len(), 2, "both slots hash at creation");
        assert_eq!(
            weapons[0],
            "CRC of weapon BaseRifle: m_wslot 0 m_ammoInClip 5 \
             m_whenWeCanFireAgain 0 m_whenPreAttackFinished 0 \
             m_whenLastReloadStarted 0 m_lastFireFrame 0 projectileStreamID 0 \
             laserID 0 m_maxShotCount 2147483647 m_curBarrel 0 \
             m_numShotsForCurBarrel 1 scatterCount 0 m_pitchLimited 0 \
             m_leechWeaponRangeActive 0 "
        );
        assert_eq!(
            weapons[1],
            "CRC of weapon SecondaryRifle: m_wslot 1 m_ammoInClip 2 \
             m_whenWeCanFireAgain 0 m_whenPreAttackFinished 0 \
             m_whenLastReloadStarted 0 m_lastFireFrame 0 projectileStreamID 0 \
             laserID 0 m_maxShotCount 2147483647 m_curBarrel 0 \
             m_numShotsForCurBarrel 1 scatterCount 0 m_pitchLimited 0 \
             m_leechWeaponRangeActive 0 "
        );
    });
}
