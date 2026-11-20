//! `OpenContain::update` compares the container's art with what it last saw
//! (`monitorConditionChanges`) before its door counts down
//! (`reference/ea-OpenContain.cpp:200-218`). A rider that leaves through a
//! door whose `DoorOpenTime` is one frame opens it, and the next update
//! sees `DOOR_1_OPENING`, redeploys the riders still inside, and only then
//! closes the door. Counting the door down first saw `DOOR_1_CLOSING` both
//! times and never redeployed. In 00-31-22 a Troop Crawler let a second
//! Mini-Gunner out at frame 14421; retail moved each of the six still
//! inside to the next fire point, the port left them where they were.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::deliver::ai_exit;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// A crawler-like transport whose door stays open one frame, carrying three
/// riflemen. With no art it has no fire points, so a redeploy puts every
/// rider at its position.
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
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Crawler
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 3
    AllowInsideKindOf = INFANTRY
    DoorOpenTime = 1
    InitialPayload = Rifleman 3
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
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
    f(&mut list, &mut ctx);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn contained(list: &ObjectList, container: usize) -> Vec<usize> {
    list.objects[container]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) => Some(contain.contained.clone()),
            _ => None,
        })
        .expect("a transport")
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let frame = ctx.frame;
    pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// Order `rider` out and run until it has left, then a few frames more.
fn let_out(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, rider: usize) {
    let module = ai_module(list, rider);
    ai_exit(list, ctx, rider, module).unwrap();
    for _ in 0..90 {
        step(list, ctx);
        if list.objects[rider].contained_by.is_none() {
            break;
        }
    }
    assert_eq!(list.objects[rider].contained_by, None, "the rider left");
    for _ in 0..3 {
        step(list, ctx);
    }
}

#[test]
fn a_one_frame_door_redeploys_the_riders_left_inside() {
    with_game(|list, ctx| {
        let template = ctx.things.find_index(b"Crawler").expect("a template");
        let team = ctx.players.players[1].default_team;
        let crawler = new_object(list, ctx, template, team, 0).unwrap();
        set_position(list, ctx, crawler, [200.0, 200.0, 0.0]).unwrap();
        for _ in 0..3 {
            step(list, ctx);
        }
        let riders = contained(list, crawler);
        assert_eq!(riders.len(), 3);
        // The first exit opens the door and closes it again; the art has
        // gone from neither door state to `DOOR_1_CLOSING` either way.
        let_out(list, ctx, riders[0]);

        // Nothing moves a rider inside but a redeploy.
        let kept = contained(list, crawler);
        assert_eq!(kept.len(), 2);
        let (leaving, staying) = (kept[0], kept[1]);
        set_position(list, ctx, staying, [300.0, 300.0, 0.0]).unwrap();
        assert_eq!(list.objects[staying].position[0], 300.0);

        // The second exit opens the closed door again. The next update sees
        // `DOOR_1_OPENING` before the door closes, and puts the rider still
        // inside back at the transport's position.
        let_out(list, ctx, leaving);
        assert_eq!(contained(list, crawler), vec![staying]);
        let at = list.objects[crawler].position;
        let pos = list.objects[staying].position;
        assert_eq!((pos[0], pos[1]), (at[0], at[1]));
    });
}
