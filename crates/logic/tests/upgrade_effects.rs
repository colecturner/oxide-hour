// `GrantScienceUpgrade`, `StatusBitsUpgrade` and `ActiveShroudUpgrade`:
// the remaining simple upgrade implementations, reached through a player
// upgrade that a lab's `GrantUpgradeCreate` completes. `GrantScienceUpgrade`
// goes through `Player::grantScience`'s grantable check; the non-grantable
// science is silently refused, as retail's `DEBUG_CRASH` is not compiled
// in. Status bits are set before they are cleared, and the new shroud
// range is followed by partition cell maintenance. The object lifecycle,
// team sweep and INI parsing are the real ones.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleKind;
use iron_dunes_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::partition::{self, CellShroudStatus, DirtyStatus};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::upgrade::on_build_complete;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science TestScience
End
Science NonGrantable
  IsGrantable = No
End
Upgrade TestUpgrade
End
Object UpgradeLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = TestUpgrade
  End
  Geometry = BOX
  GeometryMajorRadius = 10
End
Object TestTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantScienceUpgrade ModuleTag_Science
    TriggeredBy = TestUpgrade
    GrantScience = TestScience
  End
  Behavior = StatusBitsUpgrade ModuleTag_Status
    TriggeredBy = TestUpgrade
    StatusToSet = CAN_STEALTH
    StatusToClear = NO_ATTACK_FROM_AI
  End
  Behavior = ActiveShroudUpgrade ModuleTag_Shroud
    TriggeredBy = TestUpgrade
    NewShroudRange = 75.0
  End
  Behavior = GrantScienceUpgrade ModuleTag_NonGrantable
    TriggeredBy = TestUpgrade
    GrantScience = NonGrantable
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object StatusTank
  KindOf = VEHICLE
  ShroudClearingRange = 50.0
  ShroudRevealToAllRange = 100.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = StatusBitsUpgrade ModuleTag_SideEffects
    TriggeredBy = TestUpgrade
    StatusToSet = STEALTHED UNDER_CONSTRUCTION
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Weapon TestRifle
  PrimaryDamage = 5.0
  AttackRange = 100.0
End
Weapon TestGrenade
  PrimaryDamage = 40.0
  AttackRange = 100.0
End
Object LockedRanger
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TestRifle
    Weapon = SECONDARY TestGrenade
  End
  Behavior = LockWeaponCreate ModuleTag_Lock
    SlotToLock = SECONDARY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Weapon TestMineBlast
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
End
Object TestMine
  KindOf = MINE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    DetonatedBy = NEUTRAL
    NumVirtualMines = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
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
    let mut list = ObjectList::default();
    // `ActiveShroudUpgrade` maintains its partition cell at once, so the
    // manager needs the one-cell world a map-less game has.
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

#[test]
fn a_completed_upgrade_grants_a_grantable_science_and_refuses_a_non_grantable_one() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let tank = spawn(list, ctx, b"TestTank", team);
        let lab = spawn(list, ctx, b"UpgradeLab", team);
        // `NO_ATTACK_FROM_AI` starts set, so the module's clear is visible.
        list.objects[tank].status |= status_bit("NO_ATTACK_FROM_AI");
        assert_eq!(list.objects[tank].shroud_range, 0.0);
        assert!(!ctx.players.players[1].has_science(ctx.name_keys.name_to_key(b"TestScience")));

        // The lab's `GrantUpgradeCreate` completes `TestUpgrade` for its
        // player, whose `onUpgradeCompleted` sweep runs the tank's
        // modules in template order.
        on_build_complete(list, lab, ctx).unwrap();

        let grantable = ctx.name_keys.name_to_key(b"TestScience");
        let non_grantable = ctx.name_keys.name_to_key(b"NonGrantable");
        let player = &ctx.players.players[1];
        assert!(player.has_science(grantable));
        assert!(
            !player.has_science(non_grantable),
            "grantScience refuses a science whose ScienceInfo is non-grantable"
        );
        assert!(
            ctx.sciences
                .find(grantable)
                .is_some_and(|info| info.grantable),
            "the grantable science resolved through the real Science block"
        );
        assert!(
            ctx.sciences
                .find(non_grantable)
                .is_some_and(|info| !info.grantable),
            "the non-grantable science resolved through the real Science block"
        );

        let status = list.objects[tank].status;
        assert_ne!(status & status_bit("CAN_STEALTH"), 0);
        assert_eq!(status & status_bit("NO_ATTACK_FROM_AI"), 0);
        assert_eq!(list.objects[tank].shroud_range, 75.0);
        // `handlePartitionCellMaintenance` ran immediately: the object
        // recorded its new shrouding, and the neutral player's one cell
        // is shrouded where the tank stands.
        assert_eq!(list.objects[tank].sightings.shroud.how_far, 75.0);
        assert_eq!(
            list.partition.cells[0].shroud_status(0),
            CellShroudStatus::Shrouded
        );

        for tag in [
            b"ModuleTag_Science".as_slice(),
            b"ModuleTag_Status".as_slice(),
            b"ModuleTag_Shroud".as_slice(),
            b"ModuleTag_NonGrantable".as_slice(),
        ] {
            assert!(
                upgrade_executed(list, ctx, tank, tag),
                "{} executed",
                String::from_utf8_lossy(tag)
            );
        }
    });
}

#[test]
fn status_bits_upgrade_applies_set_status_side_effects() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let enemy_team = ctx.players.players[2].default_team.unwrap();
        let tank = spawn(list, ctx, b"StatusTank", team);
        let enemy_mine = spawn(list, ctx, b"TestMine", enemy_team);
        let friendly_mine = spawn(list, ctx, b"TestMine", team);
        // The manager places the three objects in their cell, and the
        // tank's `ShroudRevealToAllRange` reveals it to the neutral and
        // enemy players before the upgrade.
        partition::update(list, ctx).unwrap();
        assert!(!list.objects[tank].sightings.reveal_all_look.is_invalid());
        assert_eq!(
            list.partition.cells[0].shroud_status(2),
            CellShroudStatus::Clear
        );

        let lab = spawn(list, ctx, b"UpgradeLab", team);
        on_build_complete(list, lab, ctx).unwrap();

        let status = list.objects[tank].status;
        assert_ne!(status & status_bit("STEALTHED"), 0);
        assert_ne!(status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
        // `setStatus` maintained the cell when the stealth bit changed:
        // the reveal-to-all look is undone and the enemy player's cell is
        // no longer clear.
        assert!(list.objects[tank].sightings.reveal_all_look.is_invalid());
        // The construction-status change killed the enemy mine and
        // destroyed its own, and made the tank's partition data dirty
        // for the cells it now covers.
        for mine in [enemy_mine, friendly_mine] {
            assert_ne!(
                list.objects[mine].status & OBJECT_STATUS_DESTROYED,
                0,
                "a mine under the new construction is destroyed"
            );
        }
        assert_eq!(
            list.partition.data[tank].as_ref().unwrap().dirty,
            DirtyStatus::NeedCellUpdateAndCollisionCheck
        );
        assert!(list.partition.dirty.contains(&tank));
        // The queued undo of the reveal takes effect once the unlook
        // persistence has passed, as it does in later frames.
        ctx.frame = 100;
        partition::update(list, ctx).unwrap();
        assert_eq!(
            list.partition.cells[0].shroud_status(2),
            CellShroudStatus::Fogged
        );
        assert!(upgrade_executed(list, ctx, tank, b"ModuleTag_SideEffects"));
    });
}

#[test]
fn lock_weapon_create_locks_its_slot_permanently_once_built() {
    use iron_dunes_logic::weapon::WeaponLock;
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let ranger = spawn(list, ctx, b"LockedRanger", team);
        assert_eq!(list.objects[ranger].weapon_set.lock, WeaponLock::NotLocked);

        // `LockWeaponCreate::onBuildComplete`: `setWeaponLock(SECONDARY,
        // LOCKED_PERMANENTLY)` selects the slot and keeps the lock, so
        // `chooseBestWeaponForTarget` returns at once from then on.
        on_build_complete(list, ranger, ctx).unwrap();
        let set = &list.objects[ranger].weapon_set;
        assert_eq!(set.lock, WeaponLock::Permanently);
        assert_eq!(set.current, 1);

        // `m_needToRunOnBuildComplete` is cleared: a second call does not
        // lock again after the lock is released.
        list.objects[ranger].weapon_set.lock = WeaponLock::NotLocked;
        on_build_complete(list, ranger, ctx).unwrap();
        assert_eq!(list.objects[ranger].weapon_set.lock, WeaponLock::NotLocked);
    });
}
