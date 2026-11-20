//! `GrantStealthBehavior`, `WeaponBonusUpdate`, `OverchargeBehavior` and
//! `ProneUpdate` through the real INI, object lifecycle and frame loop.
//! The originals are `reference/ea-GrantStealthBehavior.cpp`,
//! `reference/ea-WeaponBonusUpdate.cpp`, `reference/ea-OverchargeBehavior.cpp`
//! and `reference/ea-ProneUpdate.cpp`.
use iron_dunes_core::random::Random;
use iron_dunes_data::weapon::WEAPON_BONUS_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{Helper, ModuleKind, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon TestGun
  AttackRange = 100.0
  PrimaryDamage = 1.0
End
Object StealthCarrier
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantStealthBehavior ModuleTag_Stealth
    StartRadius = 0
    FinalRadius = 20
    RadiusGrowRate = 10
    KindOf = INFANTRY VEHICLE
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object HiddenRifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = No
    StealthDelay = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object BonusSource
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WeaponBonusUpdate ModuleTag_Bonus
    RequiredAffectKindOf = INFANTRY
    BonusDuration = 150
    BonusDelay = 1000
    BonusRange = 50
    BonusConditionType = FRENZY_ONE
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TestGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object BonusRifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TestGun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object BonusStructure
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TestGun
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryHeight = 10
End
Object OverchargePlant
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OverchargeBehavior ModuleTag_Overcharge
    HealthPercentToDrainPerSecond = 3%
    NotAllowedWhenHealthBelowPercent = 50%
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryHeight = 10
End
Object ProneRifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProneUpdate ModuleTag_Prone
    DamageToFramesRatio = 1.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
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
    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    list.partition.init(&data.global_data, Some(&terrain));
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

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
    object
}

fn behavior_state(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    name: &[u8],
) -> Option<ModuleState> {
    let thing = &ctx.things.templates[list.objects[object].template];
    list.objects[object].modules.iter().find_map(|module| {
        let ModuleKind::Behavior(index) = module.kind else {
            return None;
        };
        (thing.behavior_modules[index].name == name).then(|| module.state.clone())
    })
}

/// Each constructor leaves the state its update reads: GrantStealth at
/// `StartRadius`, Overcharge inactive, Prone at zero, and the weapon
/// helper with no condition (reference/ea-GrantStealthBehavior.cpp:96-122,
/// reference/ea-OverchargeBehavior.cpp:84-95,
/// reference/ea-TempWeaponBonusHelper.cpp:43-57,
/// reference/ea-ProneUpdate.cpp:63-66).
#[test]
fn constructors_initialize_the_module_state() {
    with_game(|list, ctx| {
        let carrier = spawn(list, ctx, b"StealthCarrier");
        assert_eq!(
            behavior_state(list, ctx, carrier, b"GrantStealthBehavior"),
            Some(ModuleState::GrantStealth {
                current_scan_radius: 0.0
            })
        );
        let plant = spawn(list, ctx, b"OverchargePlant");
        assert_eq!(
            behavior_state(list, ctx, plant, b"OverchargeBehavior"),
            Some(ModuleState::Overcharge { active: false })
        );
        let prone = spawn(list, ctx, b"ProneRifleman");
        assert_eq!(
            behavior_state(list, ctx, prone, b"ProneUpdate"),
            Some(ModuleState::Prone { frames: 0 })
        );
        let rifleman = spawn(list, ctx, b"BonusRifleman");
        let helper = list.objects[rifleman]
            .modules
            .iter()
            .find(|module| module.kind == ModuleKind::Helper(Helper::TempWeaponBonus))
            .expect("a weapon's temporary bonus helper");
        assert_eq!(
            helper.state,
            ModuleState::TempWeaponBonus {
                current_bonus: -1,
                frame_to_remove: 0
            }
        );
    });
}

/// `GrantStealthBehavior::update` grows 0 to 10 to 20 at frames 1 and 2;
/// at the final radius it grants the infantry in range and destroys itself
/// (reference/ea-GrantStealthBehavior.cpp:139-179). Its `KindOf` lists
/// infantry and vehicles, as the stock GPS Scrambler's does, and
/// `isAnyKindOf` takes either.
#[test]
fn grant_stealth_grows_grants_and_destroys_itself() {
    with_game(|list, ctx| {
        let carrier = spawn(list, ctx, b"StealthCarrier");
        let carrier_id = list.objects[carrier].id;
        let target = spawn(list, ctx, b"HiddenRifleman");
        set_position(list, ctx, target, [115.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        // The frame-0 pass only advances the clock; the constructor's wake
        // is frame 1.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        // Frame 1: radius 10, the target at 15 is out of range.
        assert_eq!(list.objects[target].status & status_bit("CAN_STEALTH"), 0);
        assert!(list.find(carrier_id).is_some());

        // Frame 2: radius 20 is final: grant, then destroy.
        update_objects(list, ctx).unwrap();
        assert_ne!(list.objects[target].status & status_bit("CAN_STEALTH"), 0);
        assert!(list.find(carrier_id).is_none());
    });
}

/// `WeaponBonusUpdate::update` grants at frame 1, and its
/// `TempWeaponBonusHelper` clears the condition five frames later
/// (reference/ea-WeaponBonusUpdate.cpp:126-166,
/// reference/ea-TempWeaponBonusHelper.cpp:60-104).
#[test]
fn weapon_bonus_grants_by_kindof_and_expires() {
    with_game(|list, ctx| {
        let source = spawn(list, ctx, b"BonusSource");
        let target = spawn(list, ctx, b"BonusRifleman");
        set_position(list, ctx, target, [120.0, 100.0, 0.0]).unwrap();
        let structure = spawn(list, ctx, b"BonusStructure");
        set_position(list, ctx, structure, [110.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        let bonus = 1
            << WEAPON_BONUS_NAMES
                .iter()
                .position(|&name| name == "FRENZY_ONE")
                .unwrap() as u32;

        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_ne!(list.objects[target].weapon_bonus_condition & bonus, 0);
        // RequiredAffectKindOf = INFANTRY leaves the structure alone.
        assert_eq!(list.objects[structure].weapon_bonus_condition & bonus, 0);
        assert!(list.find(list.objects[source].id).is_some());

        // BonusDuration 150 ms is 5 frames: the helper wakes at frame 6.
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(list.objects[target].weapon_bonus_condition & bonus, 0);
    });
}

/// `ProneUpdate::update` runs every frame; with no reachable `goProne` its
/// countdown is zero, so it leaves the object alone instead of stopping
/// the frame (reference/ea-ProneUpdate.cpp:78-88).
#[test]
fn prone_update_runs_without_a_countdown() {
    with_game(|list, ctx| {
        let rifleman = spawn(list, ctx, b"ProneRifleman");
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[rifleman].status & (1 << 6), 0);
        assert_eq!(list.objects[rifleman].module_conditions, 0);
    });
}
