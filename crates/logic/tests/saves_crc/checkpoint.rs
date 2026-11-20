// CheckpointUpdate.
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::checkpoint;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::NewGameContext;
use oxide_hour_logic::player::PlayerList;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object Gate
  VisionRange = 100
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 20.0
  Behavior = CheckpointUpdate ModuleTag_01
  End
End
";

#[test]
fn a_gate_with_no_allies_near_widens_back_to_its_full_width() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    let template = data.things.find_index(b"Gate").unwrap();
    let gate = new_object(&mut list, &mut ctx, template, None, 0).unwrap();
    let module = list.objects[gate]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Checkpoint { .. }))
        .unwrap();
    list.objects[gate].geometry.minor_radius = 19.5;
    checkpoint::update(&mut list, &ctx, gate, module).unwrap();
    assert_eq!(list.objects[gate].geometry.minor_radius, 19.5 + 0.333);
    let ModuleState::Checkpoint {
        ally_near,
        enemy_near,
        max_minor_radius,
        ..
    } = list.objects[gate].modules[module].state
    else {
        unreachable!();
    };
    assert!(!ally_near && !enemy_near);
    assert_eq!(max_minor_radius, 20.0);
    // At its full width, it stays.
    list.objects[gate].geometry.minor_radius = 20.0;
    checkpoint::update(&mut list, &ctx, gate, module).unwrap();
    assert_eq!(list.objects[gate].geometry.minor_radius, 20.0);
}
