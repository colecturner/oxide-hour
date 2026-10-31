// The computer players' AIPlayer: their build lists and timers.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{AiKind, NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SideInfo America
    ResourceGatherersNormal = 3
  End
End
Object Depot
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
End
Object Dozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
End
CommandButton Command_Dozer
  Command = UNIT_BUILD
  Object = Dozer
End
CommandSet BarracksSet
  1 = Command_Dozer
End
";

fn build_entry(name: &[u8], location: [f32; 3], initially: bool) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: initially,
        num_rebuilds: 1,
        health: 50,
        ..BuildListInfo::default()
    }
}

#[test]
fn a_computer_player_builds_its_list_then_runs_its_timers() {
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
    sides.sides[2].build_list = vec![
        build_entry(b"Depot", [100.0, 0.0, 0.0], true),
        build_entry(b"Depot", [300.0, 0.0, 0.0], false),
        build_entry(b"Missing", [900.0, 0.0, 0.0], true),
    ];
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let ai = players.players[computer].ai.as_ref().unwrap();
    assert_eq!(ai.kind, AiKind::Campaign);
    assert_eq!((ai.team_timer, ai.structure_timer), (2, 2));
    // A campaign AI's production starts off.
    assert!(!players.players[computer].can_build_units);
    let team = players.players[computer].default_team;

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
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        special_powers: &data.special_powers,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let barracks = data.things.find_index(b"Barracks").unwrap();
    let factory = new_object(&mut list, &mut ctx, barracks, team, 0).unwrap();
    let factory_id = list.objects[factory].id;
    new_map(&mut list, &mut ctx).unwrap();

    let p = &ctx.players.players[computer];
    // The factory leads the list, unbuildable; the first entry is built,
    // the second gains a rebuild, and the one with no template stays.
    assert_eq!(p.build_list.len(), 4);
    assert_eq!(p.build_list[0].object_id, factory_id);
    assert_eq!(p.build_list[0].num_rebuilds, 0);
    let depot = &p.build_list[1];
    assert_eq!(depot.object_timestamp, 1);
    assert_eq!(
        (depot.is_supply_building, depot.current_gatherers),
        (true, -1)
    );
    assert_eq!(depot.desired_gatherers, 4);
    assert_eq!(depot.num_rebuilds, 1);
    assert_eq!(p.build_list[2].num_rebuilds, 2);
    assert_eq!(p.build_list[2].object_id, 0);
    assert_eq!(p.build_list[3].object_id, 0);
    // The structure is finished, where the entry put it, with its name
    // and health, on the player's default team.
    let built = list.find(depot.object_id).expect("the built structure");
    let o = &list.objects[built];
    assert_eq!(o.status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
    assert_eq!(o.position, [100.0, 0.0, 0.0]);
    assert_eq!(o.name, b"AiBuilding");
    assert_eq!(Some(o.team), team);
    // The base center takes in the factory, at the origin, and the two
    // entries with templates.
    let ai = p.ai.as_ref().unwrap();
    assert!(ai.base_center_set);
    assert_eq!(ai.base_center, [400.0 / 3.0, 0.0]);
    // The structure restarted the AI's delays.
    assert_eq!((ai.build_delay, ai.team_delay), (0, 0));

    // Frame 0: the structure timer runs; not ready, it waits two seconds.
    update_objects(&mut list, &mut ctx).unwrap();
    let ai = ctx.players.players[computer].ai.as_ref().unwrap();
    assert_eq!((ai.structure_timer, ai.build_delay), (1, 60));
    assert!(!ai.ready_to_build_structure);
    // Frame 1: ready. The second entry wants a dozer, and there is none
    // nor a command set to make one with, so its delay starts over.
    update_objects(&mut list, &mut ctx).unwrap();
    let ai = ctx.players.players[computer].ai.as_ref().unwrap();
    assert_eq!((ai.structure_timer, ai.build_delay), (0, 60));
    assert!(ai.ready_to_build_structure);
    assert_eq!(ctx.players.players[computer].build_list[2].object_id, 0);
    assert_eq!(ctx.frame, 2);

    // With a command set and the money, the next try queues a dozer at
    // the head of the team queue, for the default team, once only.
    list.objects[factory].command_set_override = b"BarracksSet".to_vec();
    ctx.players.players[computer].money = 1_000;
    ctx.players.players[computer]
        .ai
        .as_mut()
        .unwrap()
        .build_delay = 0;
    update_objects(&mut list, &mut ctx).unwrap();
    let p = &ctx.players.players[computer];
    assert_eq!(p.money, 700);
    let ai = p.ai.as_ref().unwrap();
    assert_eq!(ai.team_build_queue.len(), 1);
    let queued = &ai.team_build_queue[0];
    assert_eq!(Some(queued.team), team);
    assert!(queued.priority_build);
    assert_eq!(queued.frame_started, 2);
    let dozer = data.things.find_index(b"Dozer").unwrap();
    let order = queued.work_orders[0];
    assert_eq!((order.thing, order.factory), (dozer, factory_id));
    assert_eq!(order.num_required, 1);
    let queue = |list: &ObjectList| {
        list.objects[factory]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Production(production) => Some(production.clone()),
                _ => None,
            })
            .expect("a production queue")
    };
    let production = queue(&list);
    assert_eq!(production.unique_id, 2);
    assert_eq!(production.queue.len(), 1);
    assert_eq!(production.queue[0].production_id, 1);
    assert_eq!(production.queue[0].quantity_total, 1);
    assert_eq!(production.count_unit_type_in_queue(dozer), 1);
    // A dozer's three frames count down, and finishing it is not ported.
    ctx.players.players[computer]
        .ai
        .as_mut()
        .unwrap()
        .build_delay = 0;
    let mut finished = Ok(());
    for _ in 0..4 {
        finished = update_objects(&mut list, &mut ctx);
        if finished.is_err() {
            break;
        }
    }
    let finished = finished.expect_err("a finished dozer");
    assert_eq!(finished.kind(), std::io::ErrorKind::Unsupported);
    assert_eq!(
        finished.to_string(),
        "a factory finishing a unit is not ported"
    );
    assert_eq!(queue(&list).queue[0].frames_under_construction, 3);
    let p = &ctx.players.players[computer];
    assert_eq!(p.money, 700);
    assert_eq!(p.ai.as_ref().unwrap().team_build_queue.len(), 1);
}
