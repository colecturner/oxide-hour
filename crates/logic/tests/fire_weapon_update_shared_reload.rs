// A FireWeaponUpdate on an object whose weapon set shares its reload time.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionCivilian
  Side = Civilian
End
Weapon Emitter
  PrimaryDamage = 1.0
  PrimaryDamageRadius = 10.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 733
  ClipSize = 0
  RadiusDamageAffects = ENEMIES
End
Weapon Gun
  PrimaryDamage = 10.0
  AttackRange = 100.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999.0
  DelayBetweenShots = 100
  ClipSize = 4
  ClipReloadTime = 2000
  AutoReloadsClip = Yes
End
Object Battery
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  Body = ActiveBody ModuleTag_01
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Conditions = None
    ShareWeaponReloadTime = Yes
    Weapon = PRIMARY Gun
    Weapon = SECONDARY Gun
  End
  Behavior = FireWeaponUpdate ModuleTag_02
    Weapon = Emitter
  End
End
";

/// `privateFireWeapon` gives every weapon in a shared-reload source's
/// slots the shot's next frame and `BETWEEN_FIRING_SHOTS`, even for a
/// module's weapon in none of them (reference/community-Weapon.cpp:2766-2782).
/// ShockWave's SupW_AmericaPatriotBattery pairs `ShareWeaponReloadTime` with a
/// FireWeaponUpdate (`SupW_DefenseEmitterWeapon`, 733 ms): in ShockWave
/// oracle replay s4-superweapon-vs-toxin its three missile weapons went to
/// the emitter's next shot frame (2076 + 22) without firing.
#[test]
fn a_shared_reload_battery_waits_for_its_fire_weapon_update_shot() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    // Everyone is an enemy, even of itself, so the weapon's mask lets all
    // through.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let battery = data.things.find_index(b"Battery").unwrap();
    let battery = new_object(&mut list, &mut ctx, battery, None, 0).unwrap();
    list.objects[battery].position = [100.0, 100.0, 0.0];
    partition::update(&mut list, &mut ctx).unwrap();
    let set = |list: &ObjectList| {
        list.objects[battery]
            .weapon_set
            .weapons
            .iter()
            .flatten()
            .map(|w| (w.when_we_can_fire_again, w.ammo_in_clip))
            .collect::<Vec<_>>()
    };
    assert_eq!(set(&list).len(), 2);
    // Made on frame 0, its emitter first fires on frame 1, and 733 ms is 22
    // frames.
    frame::update_objects(&mut list, &mut ctx).unwrap();
    frame::update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(set(&list), vec![(23, 4), (23, 4)]);
    let shared_status = list.objects[battery].weapon_set.weapons[0]
        .as_ref()
        .unwrap()
        .status;
    assert_eq!(format!("{shared_status:?}"), "BetweenFiringShots");
}
