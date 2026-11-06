// `OpenContain::onCollide`'s player rule: a unit entering a container of its
// own player puts out riders of every other player before the capacity
// check, marking a `STEALTH_GARRISON` rider detected. The original advances
// its iterator before the rider can leave, so it walks a copy of the list
// (reference/ea-OpenContain.cpp:782-839).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::thing::KIND_OF_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_enter;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::properties::{set_disabled, DISABLED_HELD};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::update::Phase;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Transport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 5
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Infantry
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
Object HurtInfantry
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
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
Object StealthRider
  KindOf = INFANTRY SELECTABLE STEALTH_GARRISON
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Overlord
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 5
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object HealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HealContain ModuleTag_Heal
    ContainMax = 10
    TimeForFullHeal = 1000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
";

fn side(
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    name: &str,
    human: bool,
) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(b"playerIsHuman", DictValue::Bool(human));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionAmerica".into()),
    );
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    sides.sides.push(side(&mut keys, "", false));
    sides.sides.push(side(&mut keys, "Player_1", true));
    sides.sides.push(side(&mut keys, "Player_2", true));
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
    let player_1 = players.players[1].default_team.expect("Player_1's team");
    let player_2 = players.players[2].default_team.expect("Player_2's team");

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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, player_1, player_2);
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

fn contain_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| {
            matches!(
                m.state,
                ModuleState::Transport(_) | ModuleState::Overlord(_)
            )
        })
        .expect("a contain module")
}

fn contained(list: &ObjectList, object: usize, module: usize) -> Vec<usize> {
    match &list.objects[object].modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.contained.clone()
        }
        _ => panic!("a transport or overlord module"),
    }
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state_is_exit(list: &ObjectList, object: usize) -> bool {
    matches!(
        &list.objects[object].modules[ai_module(list, object)].state,
        ModuleState::Ai(ai) if ai
            .machine
            .as_ref()
            .is_some_and(|m| matches!(m.state, AiStateId::Exit { .. }))
    )
}

fn is_stealthed(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & status_bit("STEALTHED") != 0
}

/// `OpenContain::addToContain`'s list part, for tests that need a rider
/// already inside: the container names it and it is held.
fn seat_rider(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) {
    let module = contain_module(list, container);
    let stealth_garrison = 1
        << KIND_OF_NAMES
            .iter()
            .position(|&name| name == "STEALTH_GARRISON")
            .expect("STEALTH_GARRISON");
    let stealthy =
        ctx.things.templates[list.objects[rider].template].kind_of & stealth_garrison != 0;
    let contain = match &mut list.objects[container].modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => contain,
        _ => unreachable!("a transport or overlord module"),
    };
    contain.contained.push(rider);
    if stealthy {
        contain.stealth_units_contained += 1;
    }
    list.objects[rider].contained_by = Some(container);
    list.objects[rider].contained_by_frame = ctx.frame;
    set_disabled(list, rider, DISABLED_HELD, ctx);
}

fn stealth_detection_expiry(list: &ObjectList, object: usize) -> Option<u32> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Stealth {
                detection_expires_frame,
                ..
            } => Some(*detection_expires_frame),
            _ => None,
        })
}

#[test]
fn an_entering_unit_puts_out_a_rider_of_another_player_before_entering() {
    with_game(|list, ctx, player_1, player_2| {
        let transport = spawn(list, ctx, b"Transport", player_1, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Infantry", player_2, [140.0, 100.0, 0.0]);
        let entering = spawn(list, ctx, b"Infantry", player_1, [70.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // It is already on its way in when the other player's rider appears:
        // `canEnterObject` would refuse a new order now, but the collision
        // still has to clear the old rider.
        let module = ai_module(list, entering);
        ai_enter(
            list,
            ctx,
            entering,
            module,
            transport,
            CommandSource::Script,
        )
        .unwrap();
        seat_rider(list, ctx, transport, rider);
        assert!(!ai_state_is_exit(list, rider));
        let transport_module = contain_module(list, transport);
        assert_eq!(contained(list, transport, transport_module), [rider]);

        // Bring the two together; the partition manager hands the transport
        // the collision.
        set_position(list, ctx, entering, [100.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        // The rider is ordered out through its own AI, not plucked out; the
        // entering unit fits in the free slot beside it.
        assert!(ai_state_is_exit(list, rider));
        assert_eq!(list.objects[rider].contained_by, Some(transport));
        assert_eq!(list.objects[entering].contained_by, Some(transport));
        assert_eq!(
            contained(list, transport, transport_module),
            [rider, entering]
        );

        // The exit update clears the old rider and takes it out of the world
        // state it was held in; the entering unit stays inside.
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None);
        assert!(!ai_state_is_exit(list, rider));
        assert_eq!(list.objects[entering].contained_by, Some(transport));
        assert_eq!(contained(list, transport, transport_module), [entering]);
    });
}

#[test]
fn a_stealth_garrison_rider_is_marked_detected_before_it_leaves() {
    with_game(|list, ctx, player_1, player_2| {
        let transport = spawn(list, ctx, b"Transport", player_1, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"StealthRider", player_2, [140.0, 100.0, 0.0]);
        let entering = spawn(list, ctx, b"Infantry", player_1, [70.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // Let the rider's own StealthDelay (100 ms, three frames) pass, so
        // its detection is visible rather than waiting for the delay after
        // `markAsDetected`. The last update also schedules its StealthUpdate
        // for the frame the collision is about to happen in, as a normal
        // frame's module pass would before the partition step.
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        assert!(is_stealthed(list, rider));

        let module = ai_module(list, entering);
        ai_enter(
            list,
            ctx,
            entering,
            module,
            transport,
            CommandSource::Script,
        )
        .unwrap();
        seat_rider(list, ctx, transport, rider);
        set_position(list, ctx, entering, [100.0, 100.0, 0.0]).unwrap();
        let marked_at = ctx.frame;
        partition::update(list, ctx).unwrap();

        // `StealthUpdate::markAsDetected` runs before `aiExit`: the expiry
        // is set while the rider is still contained and its AI is leaving.
        assert_eq!(
            stealth_detection_expiry(list, rider),
            Some(marked_at + 3),
            "marked for the object's three-frame stealth delay"
        );
        assert!(ai_state_is_exit(list, rider));
        assert_eq!(list.objects[rider].contained_by, Some(transport));

        // The collision was this frame's partition step, after its module
        // pass. The next module pass runs the rider's AI (initial phase)
        // before StealthUpdate (normal phase); the direct partition call
        // above leaves StealthUpdate due in this same frame, so put it off
        // one frame. (Reaching StealthUpdate while the rider is still
        // contained instead lands in the unported
        // `recalcApparentControllingPlayer` path in `stealth.rs`; that gap
        // is reported separately, outside this task's files.)
        let stealth_module = list.objects[rider]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Stealth { .. }))
            .expect("a stealth module");
        let now = ctx.frame;
        let schedule = list.objects[rider].modules[stealth_module]
            .update
            .as_mut()
            .expect("a stealth update module");
        let index = schedule.index_in_logic;
        assert!(index >= 0, "the stealth module is scheduled");
        schedule.set_next_call_frame(now + 1, Phase::Normal);
        list.sleepy_updates
            .rebalance(&mut list.objects, index as usize);
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None);
        // The status bit follows the departure in the same update.
        assert_ne!(
            list.objects[rider].status & status_bit("DETECTED"),
            0,
            "the ejected STEALTH_GARRISON rider is marked DETECTED"
        );
    });
}

#[test]
fn a_same_player_rider_and_the_entering_object_itself_are_left_inside() {
    with_game(|list, ctx, player_1, _player_2| {
        let transport = spawn(list, ctx, b"Transport", player_1, [100.0, 100.0, 0.0]);
        let own_rider = spawn(list, ctx, b"Infantry", player_1, [140.0, 100.0, 0.0]);
        let entering = spawn(list, ctx, b"Infantry", player_1, [70.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let module = ai_module(list, entering);
        ai_enter(
            list,
            ctx,
            entering,
            module,
            transport,
            CommandSource::Script,
        )
        .unwrap();
        seat_rider(list, ctx, transport, own_rider);
        // The original compares every rider's controlling player with the
        // colliding object's; the colliding object itself is not a special
        // case, so it must not eject itself either.
        seat_rider(list, ctx, transport, entering);
        let transport_module = contain_module(list, transport);
        assert_eq!(
            contained(list, transport, transport_module),
            [own_rider, entering]
        );

        set_position(list, ctx, entering, [100.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        assert!(!ai_state_is_exit(list, own_rider));
        assert!(!ai_state_is_exit(list, entering));
        assert_eq!(list.objects[own_rider].contained_by, Some(transport));
        assert_eq!(list.objects[entering].contained_by, Some(transport));
        assert_eq!(
            contained(list, transport, transport_module),
            [own_rider, entering]
        );
    });
}

#[test]
fn an_entering_unit_puts_out_another_players_overlord_rider_before_entering() {
    with_game(|list, ctx, player_1, player_2| {
        let overlord = spawn(list, ctx, b"Overlord", player_1, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Infantry", player_2, [140.0, 100.0, 0.0]);
        let entering = spawn(list, ctx, b"Infantry", player_1, [70.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let module = ai_module(list, entering);
        ai_enter(list, ctx, entering, module, overlord, CommandSource::Script).unwrap();
        seat_rider(list, ctx, overlord, rider);
        let overlord_module = contain_module(list, overlord);
        assert_eq!(contained(list, overlord, overlord_module), [rider]);

        set_position(list, ctx, entering, [100.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        // `OpenContain::onCollide` walks an overlord's own list, not only a
        // plain transport's or garrison's.
        assert!(ai_state_is_exit(list, rider));
        assert_eq!(list.objects[entering].contained_by, Some(overlord));
        assert_eq!(
            contained(list, overlord, overlord_module),
            [rider, entering]
        );

        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(list.objects[entering].contained_by, Some(overlord));
        assert_eq!(contained(list, overlord, overlord_module), [entering]);
    });
}

#[test]
fn an_entering_unit_puts_out_another_players_heal_pad_rider_before_entering() {
    with_game(|list, ctx, player_1, player_2| {
        ctx.players.players[player_1]
            .relations
            .insert(player_2, Relationship::Enemies);
        ctx.players.players[player_2]
            .relations
            .insert(player_1, Relationship::Enemies);
        let pad = spawn(list, ctx, b"HealPad", player_1, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"HurtInfantry", player_2, [140.0, 100.0, 0.0]);
        let entering = spawn(list, ctx, b"HurtInfantry", player_1, [70.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        // The other player's unit enters the pad by its own AI, as one
        // seeking healing would.
        let module = ai_module(list, rider);
        ai_enter(list, ctx, rider, module, pad, CommandSource::Script).unwrap();
        set_position(list, ctx, rider, [100.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        assert_eq!(list.objects[rider].contained_by, Some(pad));

        let module = ai_module(list, entering);
        ai_enter(list, ctx, entering, module, pad, CommandSource::Script).unwrap();
        set_position(list, ctx, entering, [100.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        // A heal pad's riders live in `contained_by`, not in a transport
        // state; the collide rule still finds and ejects them.
        assert!(ai_state_is_exit(list, rider));
        assert_eq!(list.objects[rider].contained_by, Some(pad));
        assert_eq!(list.objects[entering].contained_by, Some(pad));

        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(list.objects[entering].contained_by, Some(pad));
    });
}
