//! A Helix's portable structure is not a passenger: `HelixContain` keeps
//! its `m_portableStructureID` and the structure rides on top of the
//! contained list, following the Helix, until it leaves or the Helix dies.
//! A second portable structure likewise falls back to the transport's list.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::body::{attempt_damage, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{ChinookFlightStatus, CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::properties::{
    clear_disabled, set_disabled, DISABLED_HELD, DISABLED_SCRIPT_DISABLED, FOREVER,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinSpeed = 1
  MinTurnSpeed = 0
End
Weapon LongGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
End
Object Helix
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300.0
    InitialHealth = 300.0
  End
  Behavior = HelixContain ModuleTag_Contain
    Slots = 5
    AllowInsideKindOf = INFANTRY VEHICLE PORTABLE_STRUCTURE
    PassengersAllowedToFire = No
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 6.0
End
Object QuietHelix
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300.0
    InitialHealth = 300.0
  End
  Behavior = HelixContain ModuleTag_Contain
    Slots = 5
    AllowInsideKindOf = INFANTRY VEHICLE PORTABLE_STRUCTURE
    ShouldDrawPips = No
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 6.0
End
Object ArmedHelix
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300.0
    InitialHealth = 300.0
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
  End
  Behavior = HelixContain ModuleTag_Contain
    Slots = 5
    AllowInsideKindOf = INFANTRY VEHICLE PORTABLE_STRUCTURE
    PassengersAllowedToFire = No
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 6.0
End
Object HelixGattlingCannon
  KindOf = PORTABLE_STRUCTURE CAN_ATTACK
  TransportSlotCount = 2
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY LongGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 6.0
  GeometryMinorRadius = 6.0
  GeometryHeight = 8.0
End
Object Target
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 8.0
  GeometryMinorRadius = 6.0
  GeometryHeight = 5.0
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
    let mine = players.players[1].default_team.unwrap();
    players.players[1].set_player_type(PlayerType::Computer, false, false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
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
    f(&mut list, &mut ctx, mine);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

/// The transport-shaped state of the object's Helix contain module.
fn helix_contain(list: &ObjectList, helix: usize) -> &oxide_hour_logic::contain::TransportContain {
    for module in &list.objects[helix].modules {
        if let ModuleState::Transport(contain) = &module.state {
            return contain;
        }
    }
    panic!("a helix contain module");
}

/// Enters `rider` into `helix` through its AI, as a player's order does.
fn enter(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, helix: usize, rider: usize) {
    let module = pathfind::ai_module(list, rider).expect("the rider's AI");
    ai_enter(list, ctx, rider, module, helix, CommandSource::Script).unwrap();
    for _ in 0..600 {
        pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
        update(list, ctx);
        if list.objects[rider].contained_by.is_some() {
            return;
        }
    }
    panic!("the rider did not enter");
}

#[test]
fn a_helix_designates_a_portable_structure_off_its_contained_list() {
    with_game(|list, ctx, mine| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        let portable = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, portable);
        let contain = helix_contain(list, helix);
        // `m_portableStructureID`, not `m_containList`.
        assert_eq!(
            contain.portable_structure_id,
            Some(list.objects[portable].id)
        );
        assert!(contain.contained.is_empty());
        assert_eq!(list.objects[portable].contained_by, Some(helix));
        // `HelixContain::addToContain` takes it without `onContaining`: it
        // is not held, has no garrisoned weapon bonus and takes no slots.
        assert_eq!(
            list.objects[portable].disabled_mask & (1 << DISABLED_HELD),
            0
        );
        assert_eq!(list.objects[portable].weapon_bonus_condition & 1, 0);
        assert_eq!(contain.extra_slots_in_use, 0);
    });
}

#[test]
fn a_helix_shows_its_slots_with_extra_slots_and_quiet_helixes_show_none() {
    use oxide_hour_logic::client::container_pips;
    with_game(|list, ctx, mine| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        assert_eq!(container_pips(list, ctx, helix), Some((5, 0, 0)));
        // The designated portable structure is off the list and takes no
        // slot; the second rides in it and takes its two.
        let first = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, first);
        assert_eq!(container_pips(list, ctx, helix), Some((5, 0, 0)));
        let second = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, second);
        assert_eq!(container_pips(list, ctx, helix), Some((5, 2, 0)));
        // `ShouldDrawPips = No`: `getContainerPipsToShow` is false.
        let quiet = spawn(list, ctx, b"QuietHelix", mine, [140.0, 100.0, 0.0]);
        assert_eq!(container_pips(list, ctx, quiet), None);
        // Something with no contain shows none either.
        assert_eq!(container_pips(list, ctx, first), None);
    });
}

#[test]
fn a_helix_portable_structure_follows_its_position_and_orientation() {
    with_game(|list, ctx, mine| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        let portable = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, portable);
        set_position(list, ctx, helix, [140.0, 120.0, 5.0]).unwrap();
        set_orientation(list, ctx, helix, 0.75).unwrap();
        update(list, ctx);
        assert_eq!(list.objects[portable].position, [140.0, 120.0, 5.0]);
        assert!((list.objects[portable].orientation - 0.75).abs() < 1e-4);
    });
}

#[test]
fn a_second_portable_structure_falls_back_to_the_contained_list() {
    with_game(|list, ctx, mine| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, first);
        let second = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, second);
        let contain = helix_contain(list, helix);
        assert_eq!(contain.portable_structure_id, Some(list.objects[first].id));
        // The designated structure stays off the list; the second rides in
        // it, as `TransportContain::addToContain` puts it.
        assert_eq!(contain.contained, vec![second]);
        assert_eq!(list.objects[second].contained_by, Some(helix));
        // Only the second, which `onContaining` saw, takes its extra slot.
        assert_eq!(contain.extra_slots_in_use, 1);
    });
}

#[test]
fn destroying_a_helix_portable_structure_clears_its_designation() {
    with_game(|list, ctx, mine| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        let portable = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, portable);
        destroy_object(list, ctx, portable).unwrap();
        let contain = helix_contain(list, helix);
        assert_eq!(contain.portable_structure_id, None);
        assert!(contain.contained.is_empty());
    });
}

#[test]
fn a_helix_reports_its_designated_portable_structure_and_it_can_fire() {
    with_game(|list, ctx, mine| {
        let theirs = ctx.players.players[0].default_team.unwrap();
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        let portable = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, portable);
        // `friend_getRider` is the portable structure: a disabledness set on
        // the Helix reaches it, and clearing it does too.
        set_disabled(list, helix, DISABLED_SCRIPT_DISABLED, ctx);
        assert_eq!(
            list.objects[portable].disabled_till_frame[DISABLED_SCRIPT_DISABLED],
            FOREVER
        );
        assert_ne!(
            list.objects[portable].disabled_mask & (1 << DISABLED_SCRIPT_DISABLED),
            0
        );
        clear_disabled(list, helix, DISABLED_SCRIPT_DISABLED, ctx);
        assert_eq!(
            list.objects[portable].disabled_mask & (1 << DISABLED_SCRIPT_DISABLED),
            0
        );

        // The designated structure's weapon works from the Helix.
        let victim = spawn(list, ctx, b"Target", theirs, [180.0, 100.0, 0.0]);
        let full = health(&list.objects[victim]);
        for _ in 0..2 {
            update(list, ctx);
        }
        ai_attack_object_with_max_shots(
            list,
            ctx,
            portable,
            pathfind::ai_module(list, portable).unwrap(),
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..20 {
            update(list, ctx);
            if health(&list.objects[victim]) < full {
                break;
            }
        }
        assert!(health(&list.objects[victim]) < full, "the rider fired");
    });
}

/// `ChinookAIUpdate::privateAttackObject`'s
/// `private___TellPortableStructureToAttackWithMe`: a player's attack order
/// to the Helix is given to its portable structure with the same shot limit,
/// even when the container does not let passengers fire. An attack the AI
/// chooses for itself is not passed on.
#[test]
fn a_helix_passes_a_player_attack_order_to_its_portable_structure() {
    with_game(|list, ctx, mine| {
        let theirs = ctx.players.players[0].default_team.unwrap();
        let helix = spawn(list, ctx, b"ArmedHelix", mine, [100.0, 100.0, 0.0]);
        let portable = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, portable);
        // Out of the gun's range, so no shot spends the limit.
        let victim = spawn(list, ctx, b"Target", theirs, [400.0, 100.0, 0.0]);
        let max_shots = |list: &ObjectList| {
            list.objects[portable].weapon_set.weapons[0]
                .as_ref()
                .expect("a loaded weapon")
                .max_shot_count
        };
        let helix_ai = pathfind::ai_module(list, helix).unwrap();
        // A Chinook holds a command while it lands or takes off; it is
        // carried out once it flies.
        let settle = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
            for _ in 0..900 {
                let ModuleState::Ai(ai) = &list.objects[helix].modules[helix_ai].state else {
                    panic!("the Helix's AI");
                };
                if ai.chinook == Some(ChinookFlightStatus::Flying) && ai.chinook_pending.is_none() {
                    return;
                }
                pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
                update(list, ctx);
            }
            panic!("the Helix did not fly");
        };
        settle(list, ctx);
        ai_attack_object_with_max_shots(list, ctx, helix, helix_ai, victim, 7, CommandSource::Ai)
            .unwrap();
        settle(list, ctx);
        assert_ne!(max_shots(list), 7, "an AI attack stays with the Helix");
        ai_attack_object_with_max_shots(
            list,
            ctx,
            helix,
            helix_ai,
            victim,
            5,
            CommandSource::Player,
        )
        .unwrap();
        settle(list, ctx);
        assert_eq!(max_shots(list), 5, "the portable structure was told");
    });
}

#[test]
fn a_dying_helix_kills_the_portable_structure_it_carries() {
    with_game(|list, ctx, mine| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        let portable = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        enter(list, ctx, helix, portable);
        let info = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 1000.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, helix, &info).unwrap();
        assert!(list.objects[portable].effectively_dead);
    });
}
