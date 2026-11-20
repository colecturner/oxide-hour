// `DemoTrapUpdate::update` reads the object's live current weapon slot
// (`getCurrentWeapon()->getWeaponSlot()`) every frame. A weapon set that
// changed after creation is followed rather than stopping with
// `Unsupported`, as long as it has a current weapon (the original
// dereferences a null one), and the stock GLADemoTrap's mode lock still
// puts it in proximity mode (SECONDARY), not the detonation slot
// (PRIMARY).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_sleepy_modules;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::weapon::WeaponLock;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `WEAPONSET_VETERAN`.
const VETERAN: u32 = 1 << 0;
/// `WEAPONSET_PLAYER_UPGRADE`.
const PLAYER_UPGRADE: u32 = 1 << 3;
/// `WEAPONSET_CRATEUPGRADE_ONE`.
const CRATEUPGRADE_ONE: u32 = 1 << 4;

// The stock GLADemoTrap values
// (`Data_INI_Object_factionbuilding.ini:14493-14550`): one weapon set
// (Conditions = None) with all three slots holding DummyWeapon, and the
// real mode slots. The extra `SlotTrap` sets let the test change the
// weapon set without a command: a plain VETERAN set, a set for the
// player-upgrade flag, and a set with no weapon at all. `SharedLockTrap`
// does the same with sets that share weapon locks across sets.
const OBJECTS: &str = "\
PlayerTemplate FactionGLA
  Side = GLA
  PlayableSide = Yes
End
Weapon DummyWeapon
End
Weapon Blast
  ProjectileObject = TrapShell
End
Object TrapShell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object GLADemoTrap
  Side = GLA
  KindOf = STRUCTURE IMMOBILE DEMOTRAP
  WeaponSet
    Conditions = None
    Weapon = PRIMARY DummyWeapon
    Weapon = SECONDARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
    AutoChooseSources = PRIMARY NONE
    AutoChooseSources = SECONDARY NONE
    AutoChooseSources = TERTIARY NONE
  End
  Body = ActiveBody ModuleTag_02
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DemoTrapUpdate ModuleTag_04
    DefaultProximityMode = Yes
    DetonationWeaponSlot = PRIMARY
    ProximityModeWeaponSlot = SECONDARY
    ManualModeWeaponSlot = TERTIARY
    TriggerDetonationRange = 40.0
    IgnoreTargetTypes = PROJECTILE UNATTACKABLE
    AutoDetonationWithFriendsInvolved = Yes
    DetonateWhenKilled = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object SlotTrap
  WeaponSet
    Conditions = None
    Weapon = PRIMARY DummyWeapon
    Weapon = SECONDARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
  End
  WeaponSet
    Conditions = VETERAN
    Weapon = PRIMARY DummyWeapon
    Weapon = SECONDARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
  End
  WeaponSet
    Conditions = VETERAN PLAYER_UPGRADE
    Weapon = PRIMARY DummyWeapon
    Weapon = SECONDARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
  End
  WeaponSet
    Conditions = VETERAN CRATEUPGRADE_ONE
  End
  Behavior = DemoTrapUpdate ModuleTag_Trap
    DefaultProximityMode = Yes
    DetonationWeaponSlot = TERTIARY
    ProximityModeWeaponSlot = SECONDARY
    ManualModeWeaponSlot = PRIMARY
    TriggerDetonationRange = 40.0
    ScanRate = 0
    DetonateWhenKilled = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object SharedLockTrap
  WeaponSet
    Conditions = None
    Weapon = PRIMARY DummyWeapon
    Weapon = SECONDARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
  End
  WeaponSet
    Conditions = VETERAN
    WeaponLockSharedAcrossSets = Yes
    Weapon = PRIMARY DummyWeapon
    Weapon = SECONDARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
  End
  WeaponSet
    Conditions = VETERAN PLAYER_UPGRADE
    WeaponLockSharedAcrossSets = Yes
    Weapon = PRIMARY DummyWeapon
    Weapon = SECONDARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
  End
  WeaponSet
    Conditions = VETERAN CRATEUPGRADE_ONE
    WeaponLockSharedAcrossSets = Yes
    Weapon = PRIMARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
  End
  Behavior = DemoTrapUpdate ModuleTag_Trap
    DefaultProximityMode = Yes
    DetonationWeaponSlot = PRIMARY
    ProximityModeWeaponSlot = SECONDARY
    ManualModeWeaponSlot = TERTIARY
    TriggerDetonationRange = 40.0
    ScanRate = 0
    DetonateWhenKilled = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object DetonationTrap
  WeaponSet
    Conditions = None
    Weapon = PRIMARY DummyWeapon
    Weapon = SECONDARY DummyWeapon
    Weapon = TERTIARY DummyWeapon
  End
  Behavior = DemoTrapUpdate ModuleTag_Trap
    DefaultProximityMode = Yes
    DetonationWeaponSlot = PRIMARY
    ProximityModeWeaponSlot = SECONDARY
    ManualModeWeaponSlot = TERTIARY
    TriggerDetonationRange = 40.0
    ScanRate = 0
    DetonationWeapon = Blast
    DetonateWhenKilled = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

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
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionGLA".into()),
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
    object
}

fn trap_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::DemoTrap(_)))
        .expect("a DemoTrapUpdate")
}

fn trap_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::demo_trap::DemoTrap {
    let module = trap_module(list, object);
    let ModuleState::DemoTrap(state) = &list.objects[object].modules[module].state else {
        unreachable!("a DemoTrapUpdate")
    };
    state
}

/// The trap's current weapon set, as the live object holds it.
fn live_set(list: &ObjectList, object: usize) -> (Option<usize>, usize) {
    let set = &list.objects[object].weapon_set;
    (set.set, set.current)
}

/// Modules wake on the frame after registration.
fn update_modules(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> std::io::Result<()> {
    ctx.frame += 1;
    update_sleepy_modules(list, ctx)
}

fn shell(list: &ObjectList, ctx: &NewObjectContext<'_>, trap_id: u32) -> Option<usize> {
    let shell = template(ctx, b"TrapShell");
    list.objects
        .iter()
        .position(|o| o.id != INVALID_ID && o.template == shell && o.producer == trap_id)
}

#[test]
fn a_stock_glademotrap_reads_its_live_weapon_slot_without_stopping() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let trap = spawn(list, ctx, b"GLADemoTrap", team);

        // `onObjectCreated` sets WEAPONSET_VETERAN and locks the default
        // (proximity) mode slot, SECONDARY, as the current weapon.
        assert_eq!(list.objects[trap].weapon_set_flags & VETERAN, VETERAN);
        assert_eq!(live_set(list, trap), (Some(0), 1));
        assert_eq!(list.objects[trap].weapon_set.lock, WeaponLock::Temporarily);
        assert_eq!(trap_state(list, trap).weapon_set, Some(0));
        assert_eq!(trap_state(list, trap).current_slot, 1);

        let result = update_modules(list, ctx);
        assert!(result.is_ok(), "{}", result.unwrap_err());

        // The live set is unchanged, so the mode lock still stands: the
        // trap is in proximity mode, not the detonation slot (PRIMARY).
        assert_eq!(live_set(list, trap), (Some(0), 1));
        assert_eq!(trap_state(list, trap).weapon_set, Some(0));
        assert_eq!(trap_state(list, trap).current_slot, 1);
        assert!(!trap_state(list, trap).detonated);
        assert!(!list.objects[trap].effectively_dead);
    });
}

#[test]
fn a_changed_weapon_set_refreshes_the_live_slot() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let trap = spawn(list, ctx, b"SlotTrap", team);
        // The VETERAN set is current, with the default (proximity) slot,
        // SECONDARY, locked as the current weapon.
        assert_eq!(live_set(list, trap), (Some(1), 1));
        assert_eq!(list.objects[trap].weapon_set.lock, WeaponLock::Temporarily);
        assert_eq!(trap_state(list, trap).weapon_set, Some(1));
        assert_eq!(trap_state(list, trap).current_slot, 1);

        // The player-upgrade flag selects the VETERAN PLAYER_UPGRADE set.
        // That set does not share locks across sets, so
        // `WeaponSet::updateWeaponSet` releases the lock and starts at
        // primary; the trap's cached slot follows the live one.
        list.objects[trap].weapon_set_flags |= PLAYER_UPGRADE;
        let result = update_modules(list, ctx);
        assert!(result.is_ok(), "{}", result.unwrap_err());
        assert_eq!(
            list.objects[trap].weapon_set_flags,
            VETERAN | PLAYER_UPGRADE
        );
        assert_eq!(live_set(list, trap), (Some(2), 0));
        assert_eq!(list.objects[trap].weapon_set.lock, WeaponLock::NotLocked);
        assert_eq!(trap_state(list, trap).weapon_set, Some(2));
        assert_eq!(trap_state(list, trap).current_slot, 0);
        // The detonation slot is TERTIARY, so PRIMARY does not detonate.
        assert!(!trap_state(list, trap).detonated);
        assert!(!list.objects[trap].effectively_dead);

        // A set with no weapon at all leaves the current slot at primary,
        // where the original's `getCurrentWeapon` is null and its update
        // dereferences it: an error here. (The player-upgrade set matches
        // as closely, and comes first, so clear that flag to make the
        // crate set the one the sparse match finder picks.)
        list.objects[trap].weapon_set_flags &= !PLAYER_UPGRADE;
        list.objects[trap].weapon_set_flags |= CRATEUPGRADE_ONE;
        let result = update_modules(list, ctx);
        let error = result.expect_err("the original dereferences no current weapon");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(
            list.objects[trap].weapon_set_flags,
            VETERAN | CRATEUPGRADE_ONE
        );
        assert_eq!(live_set(list, trap), (Some(3), 0));
        assert!(list.objects[trap]
            .weapon_set
            .weapons
            .iter()
            .all(Option::is_none));
        assert!(!trap_state(list, trap).detonated);
        assert!(!list.objects[trap].effectively_dead);
    });
}

#[test]
fn a_shared_lock_weapon_set_change_keeps_the_mode_lock_and_slot() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let trap = spawn(list, ctx, b"SharedLockTrap", team);
        // The VETERAN set shares weapon locks across sets; the default
        // (proximity) slot, SECONDARY, is locked as the current weapon.
        assert_eq!(live_set(list, trap), (Some(1), 1));
        assert_eq!(list.objects[trap].weapon_set.lock, WeaponLock::Temporarily);
        assert_eq!(trap_state(list, trap).weapon_set, Some(1));
        assert_eq!(trap_state(list, trap).current_slot, 1);

        // `WeaponSet::updateWeaponSet` rebuilds a changed shared-lock
        // set's weapons but keeps the lock and current weapon, so the
        // trap stays in proximity mode rather than falling back to the
        // detonation slot, PRIMARY.
        list.objects[trap].weapon_set_flags |= PLAYER_UPGRADE;
        let result = update_modules(list, ctx);
        assert!(result.is_ok(), "{}", result.unwrap_err());
        assert_eq!(
            list.objects[trap].weapon_set_flags,
            VETERAN | PLAYER_UPGRADE
        );
        assert_eq!(live_set(list, trap), (Some(2), 1));
        assert_eq!(list.objects[trap].weapon_set.lock, WeaponLock::Temporarily);
        assert_eq!(trap_state(list, trap).weapon_set, Some(2));
        assert_eq!(trap_state(list, trap).current_slot, 1);
        assert!(!trap_state(list, trap).detonated);
        assert!(!list.objects[trap].effectively_dead);

        // A shared-lock change keeps the current slot even when the new
        // set has no weapon there. Primary and tertiary do have weapons,
        // but the original's current weapon is null, an error here.
        list.objects[trap].weapon_set_flags &= !PLAYER_UPGRADE;
        list.objects[trap].weapon_set_flags |= CRATEUPGRADE_ONE;
        let result = update_modules(list, ctx);
        let error = result.expect_err("the original dereferences a null current weapon");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(
            list.objects[trap].weapon_set_flags,
            VETERAN | CRATEUPGRADE_ONE
        );
        assert_eq!(live_set(list, trap), (Some(3), 1));
        assert_eq!(list.objects[trap].weapon_set.lock, WeaponLock::Temporarily);
        assert!(list.objects[trap].weapon_set.weapons[0].is_some());
        assert!(list.objects[trap].weapon_set.weapons[1].is_none());
        assert!(list.objects[trap].weapon_set.weapons[2].is_some());
        assert!(!trap_state(list, trap).detonated);
        assert!(!list.objects[trap].effectively_dead);
    });
}

#[test]
fn the_detonation_slot_still_detonates_and_other_slots_do_not() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let trap = spawn(list, ctx, b"DetonationTrap", team);
        let trap_id = list.objects[trap].id;
        // An external command switches the current weapon to the
        // detonation slot, PRIMARY.
        list.objects[trap].weapon_set.current = 0;

        let result = update_modules(list, ctx);
        assert!(result.is_ok(), "{}", result.unwrap_err());
        assert_eq!(trap_state(list, trap).current_slot, 0);
        assert!(trap_state(list, trap).detonated);
        assert!(list.objects[trap].effectively_dead);
        assert!(shell(list, ctx, trap_id).is_some());
    });

    for slot in [1, 2] {
        with_game(|list, ctx, human| {
            let team = ctx.players.players[human].default_team.unwrap();
            let trap = spawn(list, ctx, b"DetonationTrap", team);
            let trap_id = list.objects[trap].id;
            // The proximity (SECONDARY) and manual (TERTIARY) modes are
            // not the detonation slot and must not detonate on their own.
            list.objects[trap].weapon_set.current = slot;

            let result = update_modules(list, ctx);
            assert!(result.is_ok(), "{}", result.unwrap_err());
            assert_eq!(trap_state(list, trap).current_slot, slot);
            assert!(!trap_state(list, trap).detonated);
            assert!(!list.objects[trap].effectively_dead);
            assert!(shell(list, ctx, trap_id).is_none());
        });
    }
}
