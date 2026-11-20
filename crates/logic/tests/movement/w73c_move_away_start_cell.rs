//! `Pathfinder::getMoveAwayFromPath` starts from the start cell's *info*
//! coordinates (`reference/community-AIPathfind.cpp:6506-6550`,
//! `reference/ea-AIPathfind.cpp:1285-1292,323-324`). `allocateInfo` only
//! gives a new info the adjusted cell; an existing info, such as one a unit
//! standing there already has, keeps its own cell. The 00-31-22 replay
//! exposes this when dozer 886 asks dozer 884 to move out of its exit path:
//! searching from the half-cell-adjusted start opened no cell to the west
//! and sent 884 south, while retail sent it west. This test puts a unit with
//! an existing cell info at the start and checks the search goes west, not
//! south.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_move_away_from_unit;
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
fn move_away_search_starts_from_an_existing_cell_info() {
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
    let mover = new_object(&mut list, &mut ctx, walker, Some(team), 0).unwrap();
    let ally = new_object(&mut list, &mut ctx, walker, Some(team), 0).unwrap();
    set_position(&mut list, &ctx, mover, [305.0, 305.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, ally, [205.0, 205.0, 0.0]).unwrap();
    // The pathfinder takes its cells' position and goal units from an
    // update; this gives the ally's start cell its existing info.
    update_objects(&mut list, &mut ctx).unwrap();

    // The mover's path runs from the ally's cell northeast to the mover,
    // as the exit-production path in 00-31-22 does.
    let module = ai_module(&list, mover).unwrap();
    let mut path = Path::default();
    path.prepend_node([305.0, 305.0, 0.0], LAYER_GROUND);
    path.prepend_node([205.0, 205.0, 0.0], LAYER_GROUND);
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    path.set_next_optimized(first, Some(last));
    path.is_optimized = true;
    match &mut list.objects[mover].modules[module].state {
        ModuleState::Ai(ai) => ai.path = Some(path),
        _ => unreachable!("an AI module"),
    }

    let ally_module = ai_module(&list, ally).unwrap();
    ai_move_away_from_unit(&mut list, &mut ctx, ally, ally_module, mover).unwrap();
    let state = match &list.objects[ally].modules[ally_module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    };
    let chosen = state.path.as_ref().expect("a move-away path");
    let end = chosen.nodes[chosen.last().unwrap()].position;
    assert!(
        end[0] < 205.0,
        "the search must start from the ally's cell and clear the path west, got {end:?}"
    );
}
