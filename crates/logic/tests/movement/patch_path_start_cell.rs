//! `Pathfinder::patchPath` starts its search from the *info* coordinates of
//! the cell the unit stands on (`reference/ea-AIPathfind.cpp:10394-10414`).
//! For a unit between cells the original shifts the start cell a cell east
//! (it adds the half cell to x twice), but `allocateInfo` only gives a new
//! info those coordinates: a cell that already holds the unit's own
//! position keeps its own. Replay Golden's tunnel defender 12997, blocked
//! and stuck at frame 53122, patched its path straight to the old path's
//! diagonal cell in retail; searching from the shifted cell took two cells
//! around instead. This test patches a stuck unit's path west and checks it
//! joins the old path at the adjacent cell.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use oxide_hour_logic::pathfind::path::Path;
use oxide_hour_logic::pathfind::{self, ai_module};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 30
  MinSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Walker
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = BOX
  GeometryMajorRadius = 17.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 15.0
End
";

#[test]
fn a_patched_path_starts_from_the_cell_holding_the_units_position() {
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
        data: vec![16; 41 * 41],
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

    let walker = data.things.find_index(b"Walker").unwrap();
    let team = ctx.players.players[1].default_team.unwrap();
    let unit = new_object(&mut list, &mut ctx, walker, Some(team), 0).unwrap();
    set_position(&mut list, &ctx, unit, [205.0, 205.0, 0.0]).unwrap();
    // The pathfinder takes its cells' position units from an update; this
    // gives the cell the unit stands on its existing info.
    update_objects(&mut list, &mut ctx).unwrap();

    // The old path runs west along the cells' corners, as a unit between
    // cells is given them.
    let module = ai_module(&list, unit).unwrap();
    let mut path = Path::default();
    for x in [150.5, 160.5, 170.5, 180.5, 190.5] {
        path.prepend_node([x, 200.5, 0.0], LAYER_GROUND);
    }
    path.prepend_node([205.0, 205.0, 0.0], LAYER_GROUND);
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    path.set_next_optimized(first, Some(last));
    path.is_optimized = true;
    let id = list.objects[unit].id;
    match &mut list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => {
            ai.path = Some(path);
            ai.is_blocked_and_stuck = true;
            ai.waiting_for_path = true;
            ai.is_final_goal = true;
            ai.requested_destination = [150.5, 200.5, 0.0];
        }
        _ => unreachable!("an AI module"),
    }
    list.pathfinder.queue.push(id);
    // The zones may be calculated on the first call, which finds no paths.
    for _ in 0..2 {
        let frame = ctx.frame;
        pathfind::process_pathfind_queue(&mut list, &mut ctx, frame).unwrap();
    }

    let state = match &list.objects[unit].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    };
    let patched = state.path.as_ref().expect("a patched path");
    let nodes: Vec<[f32; 2]> = std::iter::successors(patched.first(), |&n| patched.nodes[n].next)
        .map(|n| [patched.nodes[n].position[0], patched.nodes[n].position[1]])
        .collect();
    assert_eq!(
        nodes,
        [
            [205.0, 205.0],
            [190.5, 200.5],
            [180.5, 200.5],
            [170.5, 200.5],
            [160.5, 200.5],
            [150.5, 200.5],
        ],
        "the search must start from the unit's own cell and step straight onto the old path"
    );
}
