//! `AIUpdateInterface::destroyPath` also clears `m_isAttackPath`
//! (`reference/ea-AIUpdate.cpp:2025-2036`), and `privateMoveAwayFromUnit`
//! destroys the unit's path before it takes the move-away path
//! (`reference/ea-AIUpdate.cpp:3251-3256`). `AIAttackApproachTargetState`
//! reads the flag every update to decide whether to stop as soon as it can
//! fire (`reference/ea-AIStates.cpp:2673`). In 366648 at frame 9896, tunnel
//! defender 2558, approaching Dragon tank 1235 on an attack path, was asked
//! to move out of the way, lost both paths and then, in range, aimed in
//! retail; the port kept the stale flag, asked for a new attack path and
//! walked on. This test moves an attacker out of an ally's way and checks
//! its path is no longer an attack path.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_move_away_from_unit;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::pathfind::path::Path;
use iron_dunes_logic::pathfind::{self, ai_module};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
fn moving_out_of_the_way_drops_the_attack_path_flag() {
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

    // The mover's path runs from the ally's cell northeast to the mover.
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
    match &mut list.objects[ally].modules[ally_module].state {
        ModuleState::Ai(ai) => ai.is_attack_path = true,
        _ => unreachable!("an AI module"),
    }
    ai_move_away_from_unit(&mut list, &mut ctx, ally, ally_module, mover).unwrap();
    let state = match &list.objects[ally].modules[ally_module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    };
    assert!(state.path.is_some(), "the ally takes a move-away path");
    assert!(
        !state.is_attack_path,
        "destroying the old path for the move-away path clears the attack-path flag"
    );
}
