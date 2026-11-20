// `CleanupHazardUpdate::onObjectCreated` forces the veteran weapon set and
// caches that set's weapon template; `fireWhenReady` always uses the cached
// template. `Object::initObject` loads the veteran set at creation, and the
// live set is rebuilt at once when the veterancy flag changes. A hazard
// cleaner must therefore resolve its range from the veteran set, not from
// `weapon_set.weapons`, which can drift to another set after a promotion.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    clear_weapon_set_flag, new_object, set_position, set_weapon_set_flag, NewObjectContext,
    ObjectList,
};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
End
Weapon VeteranRifle
  AttackRange = 200.0
  PrimaryDamage = 2.0
End
Weapon EliteRifle
  AttackRange = 10.0
  PrimaryDamage = 5.0
End
Object Spill
  KindOf = CLEANUP_HAZARD
  Behavior = DestroyDie ModuleTag_Die
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Cleaner
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Stride
  WeaponSet
    Conditions = None
    Weapon = PRIMARY BaseRifle
  End
  WeaponSet
    Conditions = VETERAN
    Weapon = PRIMARY VeteranRifle
  End
  WeaponSet
    Conditions = ELITE
    Weapon = PRIMARY EliteRifle
  End
  Behavior = CleanupHazardUpdate ModuleTag_Cleanup
    WeaponSlot = PRIMARY
    ScanRate = 100
    ScanRange = 250
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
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
    let neutral = players.players[0].default_team.unwrap();
    let mine = players.players[1].default_team.unwrap();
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, neutral, mine);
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

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn hazard(list: &ObjectList, object: usize) -> (bool, iron_dunes_logic::object::ObjectId) {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::CleanupHazard { .. }))
        .expect("a CleanupHazardUpdate");
    match list.objects[object].modules[module].state {
        ModuleState::CleanupHazard {
            in_range,
            best_target,
            ..
        } => (in_range, best_target),
        _ => unreachable!(),
    }
}

#[test]
fn a_cleaner_uses_the_veteran_weapon_loaded_at_creation() {
    with_game(|list, ctx, neutral, mine| {
        let cleaner = spawn(list, ctx, b"Cleaner", mine, [50.0, 200.0, 0.0]);
        let spill = spawn(list, ctx, b"Spill", neutral, [200.0, 200.0, 0.0]);
        assert_eq!(
            list.objects[cleaner].weapon_set_flags, 1,
            "the veteran set is forced as the module is made"
        );
        let set = &list.objects[cleaner].weapon_set;
        assert!(set.made, "initObject loaded the veteran set at creation");
        assert_eq!(set.set, Some(1), "the veteran set");
        let weapon = set.weapons[0].as_ref().expect("the primary weapon");
        assert_eq!(
            ctx.weapons.get(weapon.template).expect("a weapon").name,
            b"VeteranRifle",
            "the loaded slot is the cached veteran weapon"
        );
        assert_eq!(
            weapon.ammo_in_clip,
            i32::MAX,
            "loadAmmoNow fills a clip with no size"
        );
        assert_eq!(weapon.when_we_can_fire_again, 0);

        // Modules first wake in the initial phase of frame 1; the range is
        // checked inside the first cleanup update.
        step(list, ctx);
        assert_eq!(
            list.objects[cleaner].weapon_set.set,
            Some(1),
            "the set is already loaded and unchanged"
        );
        step(list, ctx);
        let (in_range, target) = hazard(list, cleaner);
        assert!(
            in_range,
            "150 is inside the cached veteran weapon's 200 range"
        );
        assert_eq!(target, list.objects[spill].id);

        // The attack is real: it uses the veteran set and cleans the spill.
        for _ in 0..300 {
            if list.objects[spill].effectively_dead {
                break;
            }
            step(list, ctx);
        }
        assert!(list.objects[spill].effectively_dead, "the spill is cleaned");
        assert_eq!(list.objects[cleaner].weapon_set.set, Some(1));
    });
}

#[test]
fn a_promotion_rebuilds_the_ai_set_but_not_the_cached_cleanup_weapon() {
    with_game(|list, ctx, neutral, mine| {
        let cleaner = spawn(list, ctx, b"Cleaner", mine, [50.0, 200.0, 0.0]);
        let spill = spawn(list, ctx, b"Spill", neutral, [200.0, 200.0, 0.0]);
        assert_eq!(
            list.objects[cleaner].weapon_set.set,
            Some(1),
            "initObject loaded the veteran set at creation"
        );

        // What `onVeterancyLevelChanged(regular -> elite)` does: clear the
        // veteran bit, then set elite. Each change reloads the live set at
        // once; the original still holds the creation-time veteran template.
        clear_weapon_set_flag(list, ctx, cleaner, 1 << 0);
        set_weapon_set_flag(list, ctx, cleaner, 1 << 1);
        assert_eq!(
            list.objects[cleaner].weapon_set.set,
            Some(2),
            "the elite set loaded at once"
        );
        let weapon = list.objects[cleaner].weapon_set.weapons[0]
            .as_ref()
            .expect("the elite set's primary weapon");
        let elite = ctx.weapons.get(weapon.template).expect("a weapon");
        assert!(
            elite.attack_range < 150.0,
            "the live elite weapon cannot reach the spill"
        );

        // The update module first wakes on frame 1; the scan then fills in
        // the cached veteran range.
        step(list, ctx);
        step(list, ctx);
        for frame in 0..3 {
            step(list, ctx);
            let (in_range, target) = hazard(list, cleaner);
            assert!(
                in_range,
                "frame {frame}: the cached veteran range still holds at 150"
            );
            assert_eq!(target, list.objects[spill].id);
        }
        assert_eq!(
            list.objects[cleaner].weapon_set_flags,
            1 << 1,
            "the cleanup module does not force the flag again"
        );
    });
}
