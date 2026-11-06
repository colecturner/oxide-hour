// `DeliverPayloadAIUpdate` with no delivery state machine: until
// `deliverPayload` runs, the original still keeps `m_targetPos` at zero and a
// default `DeliverPayloadData`, so both dive distances are zero and only an
// aircraft at the origin reaches the dive. `m_diveState` is a member of the
// update, constructed pre-dive, and `update` advances one branch per call:
// the first update starts diving and sets `PRECISE_Z_POS`; the second ends
// the dive and clears it. No delivery state is stored, so `ai.deliver` stays
// `None`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::deliver::{Deliver, DiveState};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::locomotor::PRECISE_Z_POS;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 30
  Braking = 30
  TurnRate = 90
End
Object IdleDeliveryPlane
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL PlaneWings
  Geometry = CYLINDER
  GeometryMajorRadius = 1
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
    // The origin is the undelivered target; one wide cell covers it.
    data.global_data.partition_cell_size = 1000.0;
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
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|module| matches!(module.state, ModuleState::Ai(_)))
        .expect("the delivery AI")
}

fn deliver_of(list: &ObjectList, object: usize) -> Option<&Deliver> {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("the delivery AI")
    };
    ai.deliver.as_deref()
}

/// The update's persistent `m_diveState`.
fn dive_state_of(list: &ObjectList, object: usize) -> DiveState {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("the delivery AI")
    };
    ai.deliver_dive_state
}

/// The current locomotor's `PRECISE_Z_POS` flag, which the dive sets while
/// diving and clears when it ends.
fn precise_z_pos(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("the delivery AI")
    };
    let current = ai.current_locomotor.expect("a current locomotor");
    ai.locomotor_set.locomotors[current].flags & PRECISE_Z_POS != 0
}

fn step(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    frame: u32,
) -> Result<(), (u32, String)> {
    update_objects(list, ctx).map_err(|error| (frame, error.to_string()))
}

/// Objects register their first update for frame 1, so two calls advance
/// past it: the first at frame 0 only increments the frame. This performs
/// exactly one AI update, on frame 1.
fn update_first_frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    for _ in 0..2 {
        let frame = ctx.frame;
        if let Err((at, message)) = step(list, ctx, frame) {
            panic!("frame {at}: {message}");
        }
    }
    assert_eq!(ctx.frame, 2, "the first update frame ran");
}

/// One more frame, and so one more AI update for an object that never
/// sleeps.
fn update_next_frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let frame = ctx.frame;
    if let Err((at, message)) = step(list, ctx, frame) {
        panic!("frame {at}: {message}");
    }
    assert_eq!(ctx.frame, frame + 1, "the next update frame ran");
}

#[test]
fn an_idle_delivery_aircraft_at_the_origin_updates_without_a_delivery() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let plane = spawn(list, ctx, b"IdleDeliveryPlane", [0.0, 0.0, 0.0], team);
        for _ in 0..4 {
            let frame = ctx.frame;
            if let Err((at, message)) = step(list, ctx, frame) {
                panic!("frame {at}: {message}");
            }
        }
        assert!(
            deliver_of(list, plane).is_none(),
            "no delivery state was stored"
        );
        assert_eq!(
            dive_state_of(list, plane),
            DiveState::Post,
            "four updates ended the default dive"
        );
    });
}

#[test]
fn a_zero_dive_distance_starts_on_the_first_update_and_ends_on_the_second() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let plane = spawn(list, ctx, b"IdleDeliveryPlane", [0.0, 0.0, 0.0], team);
        assert!(!precise_z_pos(list, plane), "not precise before the dive");
        assert_eq!(dive_state_of(list, plane), DiveState::Pre);
        update_first_frame(list, ctx);
        // The original's pre-dive branch starts the dive and sets the
        // precise-height flag; the diving-end check runs on the next update.
        assert!(
            precise_z_pos(list, plane),
            "the pre-dive did not set precise height"
        );
        assert_eq!(dive_state_of(list, plane), DiveState::Diving);
        assert!(
            deliver_of(list, plane).is_none(),
            "the dive stored a fake delivery"
        );
        update_next_frame(list, ctx);
        // The default end distance is zero too, so the diving branch ends
        // the dive on the following update and clears the flag.
        assert!(
            !precise_z_pos(list, plane),
            "the post-dive left precise height set"
        );
        assert_eq!(dive_state_of(list, plane), DiveState::Post);
        assert!(
            deliver_of(list, plane).is_none(),
            "the dive stored a fake delivery"
        );
        update_next_frame(list, ctx);
        // Post-dive is final: the default state does not start another dive.
        assert!(
            !precise_z_pos(list, plane),
            "a post-dive started another dive"
        );
        assert_eq!(dive_state_of(list, plane), DiveState::Post);
        assert!(
            deliver_of(list, plane).is_none(),
            "the dive stored a fake delivery"
        );
    });
}

#[test]
fn an_idle_delivery_aircraft_away_from_the_origin_stays_pre_dive() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let plane = spawn(list, ctx, b"IdleDeliveryPlane", [100.0, 0.0, 0.0], team);
        for _ in 0..3 {
            let frame = ctx.frame;
            if let Err((at, message)) = step(list, ctx, frame) {
                panic!("frame {at}: {message}");
            }
        }
        // The zero start distance is not reached, so the pre-dive branch
        // neither sets precise height nor starts a delivery.
        assert!(!precise_z_pos(list, plane));
        assert_eq!(dive_state_of(list, plane), DiveState::Pre);
        assert!(deliver_of(list, plane).is_none());
    });
}

#[test]
fn a_pre_dive_that_reaches_the_origin_starts_diving_then_ends() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let plane = spawn(list, ctx, b"IdleDeliveryPlane", [100.0, 0.0, 0.0], team);
        update_first_frame(list, ctx);
        assert!(
            !precise_z_pos(list, plane),
            "precise height was set out of range"
        );
        assert_eq!(dive_state_of(list, plane), DiveState::Pre);
        // The original tests the distance to the zero target every update.
        set_position(list, ctx, plane, [0.0, 0.0, 0.0]).unwrap();
        update_next_frame(list, ctx);
        assert!(
            precise_z_pos(list, plane),
            "reaching the target did not start the dive"
        );
        assert_eq!(dive_state_of(list, plane), DiveState::Diving);
        assert!(
            deliver_of(list, plane).is_none(),
            "the dive stored a fake delivery"
        );
        update_next_frame(list, ctx);
        assert!(
            !precise_z_pos(list, plane),
            "the dive did not end at the zero end distance"
        );
        assert_eq!(dive_state_of(list, plane), DiveState::Post);
        assert!(
            deliver_of(list, plane).is_none(),
            "the dive stored a fake delivery"
        );
    });
}
