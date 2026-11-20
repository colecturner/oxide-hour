// `GarrisonContain::healObjects`/`healSingleObject` and
// `moveObjectsWithMe`, and `TransportContain::update`'s health regeneration:
// a garrison heals each rider `maxHealth / framesForFullHeal` a frame (max
// once it has stayed that long) from no source, and moves its riders with it
// when `MobileGarrison` is set and the container is mobile; a transport heals
// each hurt rider `maxHealth * healthRegen / 100 * SECONDS_PER_LOGICFRAME_REAL`
// a frame from the container, leaving full-health riders alone.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, health, max_health, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object HealingBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    HealObjects = Yes
    TimeForFullHeal = 1000
    IsEnclosingContainer = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object MovingBunker
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    MobileGarrison = Yes
    IsEnclosingContainer = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object FixedBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    MobileGarrison = Yes
    IsEnclosingContainer = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object WoundedGI
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 50
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object WholeGI
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HurtTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    InitialPayload = WoundedGI 1
    HealthRegen%PerSec = 25
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object WholeTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 1
    InitialPayload = WholeGI 1
    HealthRegen%PerSec = 25
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object PortableBunker
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 400
    InitialHealth = 400
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 1
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 8
  GeometryHeight = 5
End
Object RegenOverlord
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 400
    InitialHealth = 400
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    HealthRegen%PerSec = 25
    PayloadTemplateName = PortableBunker
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 8
  GeometryHeight = 5
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[1].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let frame = ctx.frame;
    pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// Order a rider in through `AIEnterState`, as a player or script order
/// does, and return the frame in which the container took it.
fn enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> u32 {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..900 {
        let frame = ctx.frame;
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(container) {
            assert_eq!(list.objects[rider].contained_by_frame, frame);
            return frame;
        }
    }
    panic!("the rider did not enter the container");
}

fn contained_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    let module = list.objects[container]
        .modules
        .iter()
        .position(|m| {
            matches!(
                m.state,
                ModuleState::Garrison(_) | ModuleState::Transport(_) | ModuleState::Overlord(_)
            )
        })
        .expect("a container module");
    match &list.objects[container].modules[module].state {
        ModuleState::Garrison(state) => state.contain.contained.clone(),
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.contained.clone()
        }
        _ => unreachable!("a container module"),
    }
}

fn active_body(list: &ObjectList, object: usize) -> &oxide_hour_logic::body::ActiveBody {
    let module = list.objects[object].body.expect("a body module");
    match &list.objects[object].modules[module].state {
        ModuleState::ActiveBody(body) => body,
        _ => panic!("an active body"),
    }
}

/// Damage through `Object::attemptDamage` with the default (unarmored)
/// body, so the health moves by the amount.
fn damage(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize, amount: f32) {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|&n| n == "EXPLOSION")
            .expect("the explosion damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|&n| n == "NONE")
            .expect("the none death type"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
}

#[test]
fn garrison_heal_objects_heals_a_half_health_rider_every_frame() {
    with_game(|list, ctx| {
        let bunker = spawn(list, ctx, b"HealingBunker", [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"WoundedGI", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let entry_frame = enter(list, ctx, bunker, rider);
        assert_eq!(list.objects[rider].contained_by, Some(bunker));
        // `TimeForFullHeal = 1000` is thirty frames; a 100-health rider
        // gains `100 / 30` each frame, starting with the entry frame.
        let per_frame = max_health(&list.objects[rider]) / 30.0;
        assert!((health(&list.objects[rider]) - (50.0 + per_frame)).abs() < 1e-4);
        // `healSingleObject` leaves the healing source unset.
        assert_eq!(
            active_body(list, rider).last_damage_source,
            oxide_hour_logic::object::INVALID_ID
        );
        assert_eq!(active_body(list, rider).last_healing_timestamp, entry_frame);

        for _ in 0..9 {
            step(list, ctx);
        }
        assert!(
            (health(&list.objects[rider]) - (50.0 + 10.0 * per_frame)).abs() < 1e-4,
            "ten updates heal ten shares"
        );

        while ctx.frame < entry_frame + 30 {
            step(list, ctx);
        }
        assert_eq!(ctx.frame, entry_frame + 30);
        assert_eq!(
            health(&list.objects[rider]),
            max_health(&list.objects[rider])
        );
        assert_eq!(list.objects[rider].contained_by, Some(bunker));
    });
}

#[test]
fn garrison_heal_completion_sets_health_to_max() {
    with_game(|list, ctx| {
        let bunker = spawn(list, ctx, b"HealingBunker", [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"WoundedGI", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let entry_frame = enter(list, ctx, bunker, rider);
        // Stop at the frame whose update first has the full stay.
        while ctx.frame < entry_frame + 30 {
            step(list, ctx);
        }
        damage(list, ctx, rider, 90.0);
        assert!((health(&list.objects[rider]) - 10.0).abs() < 1e-4);

        // The completion branch sets the amount to max, not a share.
        step(list, ctx);
        assert_eq!(
            health(&list.objects[rider]),
            max_health(&list.objects[rider])
        );
        assert_eq!(list.objects[rider].contained_by, Some(bunker));
    });
}

#[test]
fn transport_health_regen_heals_a_hurt_rider_and_leaves_a_whole_one_alone() {
    with_game(|list, ctx| {
        let hurt_transport = spawn(list, ctx, b"HurtTransport", [100.0, 100.0, 0.0]);
        let whole_transport = spawn(list, ctx, b"WholeTransport", [200.0, 100.0, 0.0]);
        // An object made at frame zero first updates at frame one, which
        // makes each initial payload and then heals it.
        for _ in 0..3 {
            step(list, ctx);
            if !contained_riders(list, hurt_transport).is_empty() {
                break;
            }
        }

        let hurt = contained_riders(list, hurt_transport)[0];
        let whole = contained_riders(list, whole_transport)[0];
        assert_eq!(list.objects[hurt].contained_by, Some(hurt_transport));
        assert_eq!(list.objects[whole].contained_by, Some(whole_transport));

        let per_frame = max_health(&list.objects[hurt]) * 25.0 / 100.0 / 30.0;
        assert!((health(&list.objects[hurt]) - (50.0 + per_frame)).abs() < 1e-4);
        // The healing names the transport as its source, as `attemptHealing`
        // does; a full-health rider is not healed at all.
        assert_eq!(
            active_body(list, hurt).last_damage_source,
            list.objects[hurt_transport].id
        );
        assert_eq!(health(&list.objects[whole]), 100.0);
        assert_eq!(active_body(list, whole).last_healing_timestamp, 0xffff_ffff);

        let before = health(&list.objects[hurt]);
        for _ in 0..5 {
            step(list, ctx);
        }
        assert!((health(&list.objects[hurt]) - (before + 5.0 * per_frame)).abs() < 1e-4);
        assert_eq!(health(&list.objects[whole]), 100.0);
        assert_eq!(active_body(list, whole).last_healing_timestamp, 0xffff_ffff);
    });
}

#[test]
fn overlord_health_regen_heals_the_riders_of_its_redirected_rider() {
    with_game(|list, ctx| {
        let carrier = spawn(list, ctx, b"RegenOverlord", [100.0, 100.0, 0.0]);
        let mut portable = None;
        for _ in 0..5 {
            step(list, ctx);
            if let Some(&first) = contained_riders(list, carrier).first() {
                portable = Some(first);
                break;
            }
        }
        let portable = portable.expect("the overlord made its payload");
        assert_eq!(contained_riders(list, carrier), vec![portable]);

        let passenger = spawn(list, ctx, b"WoundedGI", [100.0, 105.0, 0.0]);
        enter(list, ctx, portable, passenger);
        assert_eq!(list.objects[passenger].contained_by, Some(portable));

        // `OverlordContain::getContainedItemsList` forwards to the contain of
        // its first rider once redirection is on, so the regen heals the
        // portable structure's hurt passenger, not the structure itself.
        let max = max_health(&list.objects[passenger]);
        assert!(health(&list.objects[passenger]) < max);
        let per_frame = max * 25.0 / 100.0 / 30.0;
        let before = health(&list.objects[passenger]);
        step(list, ctx);
        assert!(
            (health(&list.objects[passenger]) - (before + per_frame)).abs() < 1e-4,
            "the overlord heals the rider its first rider carries"
        );
        assert_eq!(
            active_body(list, passenger).last_damage_source,
            list.objects[carrier].id
        );
    });
}

#[test]
fn mobile_garrison_moves_its_riders_with_a_mobile_container() {
    with_game(|list, ctx| {
        let bunker = spawn(list, ctx, b"MovingBunker", [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"WholeGI", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        enter(list, ctx, bunker, rider);
        assert_eq!(list.objects[rider].position, [100.0, 100.0, 0.0]);

        set_position(list, ctx, bunker, [140.0, 140.0, 0.0]).unwrap();
        step(list, ctx);
        assert_eq!(list.objects[rider].position, [140.0, 140.0, 0.0]);
        assert_eq!(list.objects[rider].contained_by, Some(bunker));
    });
}

#[test]
fn immobile_garrison_with_mobile_garrison_set_does_not_move_its_riders() {
    with_game(|list, ctx| {
        let bunker = spawn(list, ctx, b"FixedBunker", [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"WholeGI", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        enter(list, ctx, bunker, rider);
        assert_eq!(list.objects[rider].position, [100.0, 100.0, 0.0]);

        set_position(list, ctx, bunker, [140.0, 140.0, 0.0]).unwrap();
        step(list, ctx);
        assert_eq!(list.objects[rider].position, [100.0, 100.0, 0.0]);
        assert_eq!(list.objects[rider].contained_by, Some(bunker));
    });
}
