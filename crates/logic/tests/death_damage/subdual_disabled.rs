//! Disabledness side effects of subdual damage: `Object::setDisabled` /
//! `clearDisabled` pause and unpause special-power countdowns, pass a
//! disabledness to a container's first rider and a spawner's live slaves,
//! and `ActiveBody::onSubdualChange` sets or clears `DISABLED_SUBDUED` for
//! every non-projectile. The synthetic bodies use the stock Scud Storm's
//! field names, with a cap of 100 so that 150 subdual damage crosses it.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::{ai_enter, ai_move_to_position};
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, estimate_damage, health, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::properties::{clear_disabled, set_disabled, DISABLED_HELD, FOREVER};
use oxide_hour_logic::special_power::SpecialPowerTimer;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `DISABLED_SUBDUED`.
const DISABLED_SUBDUED: usize = 10;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
SpecialPower SubdualPower
  ReloadTime = 1000
End
Object GarrisonBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    SubdualDamageCap = 100
    SubdualDamageHealRate = 30000
    SubdualDamageHealAmount = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SubdualPower
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object PlainTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SubdualPower
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object HeldOverlord
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SubdualPower
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object Rider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object StingerSite
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 0
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = StingerSoldier
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object StingerSoldier
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
End
Object UndeadVehicle
  KindOf = VEHICLE
  Body = UndeadBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
    SecondLifeMaxHealth = 50
    SubdualDamageCap = 100
    SubdualDamageHealRate = 500
    SubdualDamageHealAmount = 50
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
End
Object Plain
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// Order a rider into a container through `AIEnterState`, as a player or
/// script order does; `update_enter_move` then calls the container's
/// `addToContain`/`onContaining` path.
fn enter_container(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider did not enter the container");
}

fn power_timer(list: &ObjectList, object: usize) -> &SpecialPowerTimer {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer),
            _ => None,
        })
        .expect("a special power timer")
}

fn spawn_ids(list: &ObjectList, object: usize) -> Vec<u32> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
            _ => None,
        })
        .expect("a SpawnBehavior")
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn subdued(list: &ObjectList, object: usize) -> bool {
    list.objects[object].disabled_mask & (1 << DISABLED_SUBDUED) != 0
}

#[test]
fn subduing_a_garrisoned_building_disables_it_and_pauses_its_power_but_not_its_rider() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let building = spawn(list, ctx, b"GarrisonBuilding", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", team, [120.0, 100.0, 0.0]);
        enter_container(list, ctx, building, rider);
        assert_eq!(list.objects[rider].contained_by, Some(building));
        assert_eq!(power_timer(list, building).paused_count, 0);

        let available = power_timer(list, building).available_on_frame;
        let hit_frame = ctx.frame;
        let info = DamageInfo {
            damage_type: damage_type("SUBDUAL_BUILDING"),
            death_type: 0,
            source: None,
            amount: 150.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, building, &info).unwrap();

        assert!(subdued(list, building));
        // `OpenContain::friend_getRider` is null, so a garrison's rider
        // does not share the disabledness.
        assert!(!subdued(list, rider));
        let timer = power_timer(list, building);
        assert_eq!(timer.paused_count, 1);
        assert_eq!(timer.paused_on_frame, hit_frame);
        assert_eq!(timer.available_on_frame, available);
        assert_eq!(ctx.frame, hit_frame);

        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(ctx.frame, hit_frame + 30);
        clear_disabled(list, building, DISABLED_SUBDUED, ctx);

        assert!(!subdued(list, building));
        assert!(!subdued(list, rider));
        let timer = power_timer(list, building);
        assert_eq!(timer.paused_count, 0);
        assert_eq!(timer.available_on_frame, available + 30);
    });
}

#[test]
fn an_ordinary_transports_rider_does_not_share_the_disabledness() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let transport = spawn(list, ctx, b"PlainTransport", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", team, [120.0, 100.0, 0.0]);
        enter_container(list, ctx, transport, rider);
        // Containing a rider sets it held; clear that so the transport's
        // own disabledness is what the rider could receive.
        clear_disabled(list, rider, DISABLED_HELD, ctx);

        set_disabled(list, transport, DISABLED_SUBDUED, ctx);
        assert!(subdued(list, transport));
        assert!(!subdued(list, rider));

        clear_disabled(list, transport, DISABLED_SUBDUED, ctx);
        assert!(!subdued(list, transport));
        assert!(!subdued(list, rider));
    });
}

#[test]
fn a_spawner_passes_a_disabledness_to_its_live_slaves_and_clears_it() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let spawner = spawn(list, ctx, b"StingerSite", team, [100.0, 100.0, 0.0]);
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            if !spawn_ids(list, spawner).is_empty() {
                break;
            }
        }
        let slaves: Vec<usize> = spawn_ids(list, spawner)
            .into_iter()
            .filter_map(|id| list.find(id))
            .collect();
        assert!(!slaves.is_empty(), "the spawner made a live slave");

        // `orderSlavesDisabledUntil` idles each slave before disabling it.
        let slave = slaves[0];
        let ai = ai_module(list, slave);
        ai_move_to_position(list, ctx, slave, ai, [300.0, 300.0, 0.0], CommandSource::Ai).unwrap();
        assert!(matches!(
            &list.objects[slave].modules[ai].state,
            ModuleState::Ai(ai) if ai.is_moving()
        ));

        set_disabled(list, spawner, DISABLED_SUBDUED, ctx);
        assert!(subdued(list, spawner));
        for &slave in &slaves {
            assert!(subdued(list, slave));
        }
        assert!(matches!(
            &list.objects[slave].modules[ai].state,
            ModuleState::Ai(ai)
                if ai
                    .machine
                    .as_ref()
                    .is_some_and(|machine| matches!(machine.state, AiStateId::Idle))
        ));

        clear_disabled(list, spawner, DISABLED_SUBDUED, ctx);
        assert!(!subdued(list, spawner));
        for &slave in &slaves {
            assert!(!subdued(list, slave));
        }
    });
}

#[test]
fn held_never_pauses_a_special_power_but_still_reaches_an_overlords_first_rider() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let overlord = spawn(list, ctx, b"HeldOverlord", team, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rider", team, [120.0, 100.0, 0.0]);
        enter_container(list, ctx, overlord, rider);
        // Containing a rider sets it held; clear that first so the
        // overlord's own held disabledness is what the rider receives.
        clear_disabled(list, rider, DISABLED_HELD, ctx);
        assert_eq!(list.objects[rider].disabled_mask & (1 << DISABLED_HELD), 0);

        let available = power_timer(list, overlord).available_on_frame;
        let paused_on = power_timer(list, overlord).paused_on_frame;
        set_disabled(list, overlord, DISABLED_HELD, ctx);

        assert_ne!(
            list.objects[overlord].disabled_mask & (1 << DISABLED_HELD),
            0
        );
        assert_ne!(list.objects[rider].disabled_mask & (1 << DISABLED_HELD), 0);
        let timer = power_timer(list, overlord);
        assert_eq!(timer.paused_count, 0);
        assert_eq!(timer.paused_on_frame, paused_on);
        assert_eq!(timer.available_on_frame, available);
    });
}

#[test]
fn an_object_without_powers_riders_or_slaves_toggles_the_bit_once() {
    with_game(|list, ctx, _human| {
        let plain = spawn(list, ctx, b"Plain", 0, [100.0, 100.0, 0.0]);
        let before = health(&list.objects[plain]);
        assert!(!subdued(list, plain));

        set_disabled(list, plain, DISABLED_SUBDUED, ctx);
        assert!(subdued(list, plain));
        assert_eq!(
            list.objects[plain].disabled_till_frame[DISABLED_SUBDUED],
            FOREVER
        );
        // Setting it again is the same edge, not a second pause.
        set_disabled(list, plain, DISABLED_SUBDUED, ctx);
        assert!(subdued(list, plain));

        clear_disabled(list, plain, DISABLED_SUBDUED, ctx);
        assert!(!subdued(list, plain));
        assert_eq!(list.objects[plain].disabled_till_frame[DISABLED_SUBDUED], 0);
        // Clearing it again is a no-op, not a second edge.
        clear_disabled(list, plain, DISABLED_SUBDUED, ctx);
        assert!(!subdued(list, plain));
        assert_eq!(health(&list.objects[plain]), before);
    });
}

/// An `UndeadBody` (the Battle Bus's) parses `ActiveBody`'s fields, its
/// subdual cap among them, so subdual damage estimates and lands on it as on
/// an `ActiveBody` (`ActiveBody::estimateDamage`, `ActiveBody.cpp:288-317`).
/// In the Golden replay at frame 21888 a guarding ECM Tank's vehicle
/// disabler estimated nothing against a Battle Bus, so the port's guard scan
/// found no target while retail's attacked the bus.
#[test]
fn an_undead_body_takes_subdual_damage_like_an_active_body() {
    with_game(|list, ctx, _human| {
        let bus = spawn(list, ctx, b"UndeadVehicle", 0, [100.0, 100.0, 0.0]);
        let subdual = damage_type("SUBDUAL_VEHICLE");
        assert_eq!(
            estimate_damage(list, ctx, bus, subdual, 60.0).unwrap(),
            60.0
        );
        let info = DamageInfo {
            damage_type: subdual,
            death_type: 0,
            source: None,
            amount: 150.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, bus, &info).unwrap();
        assert!(subdued(list, bus), "the cap is crossed");
        assert_eq!(health(&list.objects[bus]), 100.0);
    });
}
