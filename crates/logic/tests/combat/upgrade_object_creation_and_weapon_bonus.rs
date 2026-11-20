// `ObjectCreationUpgrade` and `WeaponBonusUpgrade`, through a player
// upgrade that `GrantUpgradeCreate` completes on a built object. The
// object creation list is made with the upgraded object as its primary;
// the weapon bonus sets `WEAPONBONUSCONDITION_PLAYER_UPGRADE`, which the
// real weapon path reads through `computeBonus`. Parsing and the object
// lifecycle are the real ones.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::frame;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::path::Path;

/// `WEAPONBONUSCONDITION_PLAYER_UPGRADE`, the fifth entry of
/// `WEAPON_BONUS_NAMES`.
const WEAPONBONUSCONDITION_PLAYER_UPGRADE: u32 = 1 << 5;
/// `WEAPONSET_PLAYER_UPGRADE`, the fourth entry of `WEAPON_SET_NAMES`.
const WEAPONSET_PLAYER_UPGRADE: u32 = 1 << 3;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_Drone
End
Upgrade Upgrade_Bonus
End
Upgrade Upgrade_Set
End
ObjectCreationList OCL_TestDrone
  CreateObject
    ObjectNames = TestDrone
    Count = 1
    Disposition = LIKE_EXISTING
  End
End
Weapon TestAPRifle
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 30.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  WeaponSpeed = 99999.0
  DelayBetweenShots = 0
  ClipSize = 0
  RadiusDamageAffects = ENEMIES
  WeaponBonus = PLAYER_UPGRADE DAMAGE 125%
End
Object TestDrone
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object DroneHost
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ObjectCreationUpgrade ModuleTag_Drone
    UpgradeObject = OCL_TestDrone
    TriggeredBy = Upgrade_Drone
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object DroneLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Drone
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
Object BonusShooter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = FireWeaponUpdate ModuleTag_Fire
    Weapon = TestAPRifle
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Bonus
  End
  Behavior = WeaponBonusUpgrade ModuleTag_Bonus
    TriggeredBy = Upgrade_Bonus
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object BonusTarget
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Locomotor Feet
  Surfaces = GROUND
End
Locomotor Hover
  Surfaces = GROUND
End
Object RegressionHero
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Feet
  Locomotor = SET_NORMAL_UPGRADED Hover Feet
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Set
  End
  Behavior = WeaponSetUpgrade ModuleTag_Weapons
    TriggeredBy = Upgrade_Set
  End
  Behavior = LocomotorSetUpgrade ModuleTag_Locomotors
    TriggeredBy = Upgrade_Set
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
";

/// The opt-in stock test's own objects; the stock `OCL_AmericanBattleDrone`
/// itself comes from the installation's `Data\INI\ObjectCreationList.ini`.
const STOCK_OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Upgrade Upgrade_StockDrone
End
Object AmericaVehicleBattleDrone
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object StockDroneHost
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ObjectCreationUpgrade ModuleTag_Drone
    UpgradeObject = OCL_AmericanBattleDrone
    TriggeredBy = Upgrade_StockDrone
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object StockDroneLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_StockDrone
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    with_ini(OBJECTS.as_bytes(), f);
}

fn with_ini<F>(ini: &[u8], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(ini, LoadType::Overwrite, None).unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1", "Player_2"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        if name == "Player_1" {
            set(b"playerEnemies", DictValue::AsciiString("Player_2".into()));
        }
        if name == "Player_2" {
            set(b"playerEnemies", DictValue::AsciiString("Player_1".into()));
        }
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
    data.global_data.partition_cell_size = 40.0;
    // Everyone is an enemy, even of itself, so the shot's radius damage
    // mask reaches the target.
    let count = players.players.len();
    for player in &mut players.players {
        player.relations = (0..count).map(|p| (p, Relationship::Enemies)).collect();
    }
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, None);
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 2,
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
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap()
}

/// The upgrade mux of the object's behavior module with this module tag.
fn upgrade_executed(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    tag: &[u8],
) -> bool {
    let template = &ctx.things.templates[list.objects[object].template];
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| {
            matches!(m.kind, ModuleKind::Behavior(i)
                if template.behavior_modules[i].tag == tag)
        })
        .unwrap_or_else(|| panic!("a {} module", String::from_utf8_lossy(tag)));
    list.objects[object].modules[module]
        .upgrade
        .as_ref()
        .unwrap_or_else(|| panic!("an upgrade mux on {}", String::from_utf8_lossy(tag)))
        .executed
}

/// The objects whose producer is the given object, in creation order.
fn produced_by(list: &ObjectList, producer: u32) -> Vec<usize> {
    (0..list.objects.len())
        .filter(|&i| list.objects[i].producer == producer)
        .collect()
}

#[test]
fn object_creation_upgrade_makes_the_list_once_at_the_upgraded_object() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let host = spawn(list, ctx, b"DroneHost", team);
        let lab = spawn(list, ctx, b"DroneLab", team);
        list.objects[host].position = [12.5, 7.5, 0.0];
        list.objects[host].orientation = 1.25;
        // The transform is the angle's, as `setOrientation` builds it.
        list.objects[host].rotation = None;
        let host_id = list.objects[host].id;
        assert_eq!(produced_by(list, host_id), Vec::<usize>::new());
        assert!(!upgrade_executed(list, ctx, host, b"ModuleTag_Drone"));

        // The lab's `GrantUpgradeCreate` completes `Upgrade_Drone` for its
        // player; the sweep reaches the already-made host and its module
        // runs the OCL with the host as the primary.
        on_build_complete(list, lab, ctx).unwrap();
        let made = produced_by(list, host_id);
        assert_eq!(made.len(), 1, "the list creates exactly one object");
        let drone = made[0];
        assert_eq!(list.objects[drone].template, template(ctx, b"TestDrone"));
        assert_eq!(list.objects[drone].position, list.objects[host].position);
        assert_eq!(
            list.objects[drone].orientation,
            list.objects[host].orientation
        );
        assert!(upgrade_executed(list, ctx, host, b"ModuleTag_Drone"));

        // The executed mux keeps the list from running again.
        on_build_complete(list, lab, ctx).unwrap();
        frame::update_objects(list, ctx).unwrap();
        assert_eq!(produced_by(list, host_id).len(), 1);
    });
}

#[test]
fn weapon_bonus_upgrade_sets_the_player_upgrade_condition() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let enemy = ctx.players.players[2].default_team.unwrap();
        let shooter = spawn(list, ctx, b"BonusShooter", team);
        let target = spawn(list, ctx, b"BonusTarget", enemy);
        let position = [10.0, 10.0, 0.0];
        list.objects[shooter].position = position;
        list.objects[target].position = position;
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[shooter].weapon_bonus_condition, 0);

        // Before the upgrade the weapon fires its base damage: `computeBonus`
        // sees no condition, so `TestAPRifle`'s damage stays at 10.
        let first = fire_once(list, ctx, target);
        assert_eq!(first, 10.0);
        assert_eq!(list.objects[shooter].weapon_bonus_condition, 0);
        assert!(!upgrade_executed(list, ctx, shooter, b"ModuleTag_Bonus"));

        // Completing the upgrade sets bit 5; the same weapon now reads the
        // `PLAYER_UPGRADE` bonus and deals 125% of its damage.
        on_build_complete(list, shooter, ctx).unwrap();
        assert_eq!(
            list.objects[shooter].weapon_bonus_condition,
            WEAPONBONUSCONDITION_PLAYER_UPGRADE
        );
        // The bonus condition is not the `WeaponSetUpgrade` flag.
        assert_eq!(list.objects[shooter].weapon_set_flags, 0);
        assert!(upgrade_executed(list, ctx, shooter, b"ModuleTag_Bonus"));
        let second = fire_once(list, ctx, target);
        assert_eq!(second, 12.5);
    });
}

#[test]
fn weapon_set_and_locomotor_set_upgrades_keep_their_existing_arms() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let hero = spawn(list, ctx, b"RegressionHero", team);
        assert_eq!(list.objects[hero].weapon_set_flags, 0);
        assert!(!upgrade_executed(list, ctx, hero, b"ModuleTag_Weapons"));
        assert!(!upgrade_executed(list, ctx, hero, b"ModuleTag_Locomotors"));

        on_build_complete(list, hero, ctx).unwrap();
        assert_ne!(
            list.objects[hero].weapon_set_flags & WEAPONSET_PLAYER_UPGRADE,
            0
        );
        assert!(upgrade_executed(list, ctx, hero, b"ModuleTag_Weapons"));
        assert!(upgrade_executed(list, ctx, hero, b"ModuleTag_Locomotors"));
        let ai = list.objects[hero]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai),
                _ => None,
            })
            .expect("the AI module");
        assert!(ai.upgraded_locomotors);
        assert_eq!(ai.current_locomotor_set, Some(1));

        // An upgrade that never runs runs no implementation: this host's
        // `Upgrade_Drone` is not completed for its player.
        let idle = spawn(list, ctx, b"DroneHost", team);
        let idle_id = list.objects[idle].id;
        assert_eq!(produced_by(list, idle_id), Vec::<usize>::new());
        assert!(!upgrade_executed(list, ctx, idle, b"ModuleTag_Drone"));
    });
}

/// Opt-in: `OXIDE_HOUR_INSTALL=<Zero Hour dir>`. The shipped
/// `OCL_AmericanBattleDrone` is loaded from `Data\INI\ObjectCreationList.ini`
/// and run by an `ObjectCreationUpgrade` with its host as the primary.
#[test]
fn stock_object_creation_upgrade_uses_the_shipped_list() -> std::io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let mut fs = FileSystem::open(Path::new(&game), None)?;
    let mut stock = Vec::new();
    assert!(
        fs.copy(b"Data\\INI\\ObjectCreationList.ini", &mut stock)?
            .is_some(),
        "the installation has ObjectCreationList.ini"
    );
    let mut ini = stock;
    ini.extend_from_slice(STOCK_OBJECTS.as_bytes());
    with_ini(&ini, |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let host = spawn(list, ctx, b"StockDroneHost", team);
        let lab = spawn(list, ctx, b"StockDroneLab", team);
        list.objects[host].position = [12.5, 7.5, 0.0];
        let host_id = list.objects[host].id;
        let host_position = list.objects[host].position;

        on_build_complete(list, lab, ctx).unwrap();
        let made = produced_by(list, host_id);
        assert_eq!(made.len(), 1, "the shipped list creates one battle drone");
        assert_eq!(
            list.objects[made[0]].template,
            template(ctx, b"AmericaVehicleBattleDrone")
        );
        // `OCL_AmericanBattleDrone` offsets the drone ten above its primary.
        assert_eq!(
            list.objects[made[0]].position,
            [host_position[0], host_position[1], host_position[2] + 10.0]
        );
        assert!(upgrade_executed(list, ctx, host, b"ModuleTag_Drone"));
    });
    Ok(())
}

/// Run frames until the target loses health, and return the drop. The
/// shooter's `FireWeaponUpdate` fires where it stands, inside the blast
/// radius the target shares.
fn fire_once(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, target: usize) -> f32 {
    for _ in 0..20 {
        let before = body::health(&list.objects[target]);
        frame::update_objects(list, ctx).unwrap();
        let after = body::health(&list.objects[target]);
        if after < before {
            return before - after;
        }
    }
    panic!("the weapon never fired");
}
