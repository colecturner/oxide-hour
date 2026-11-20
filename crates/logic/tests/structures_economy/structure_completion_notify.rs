//! `Player::onStructureConstructionComplete` tells the script engine that
//! the object counts changed once a structure stops being under construction
//! (`reference/checkouts/community/GeneralsMD/Code/GameEngine/Source/Common/
//! RTS/Player.cpp:1632-1636`). Conditions such as
//! `PLAYER_HAS_OBJECT_COMPARISON` cache against
//! `ScriptEngine::getFrameObjectCountChanged`, so the completion frame must
//! move that counter even though no object was created or destroyed.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button_at_position;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::CommandSource;
use oxide_hour_logic::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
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
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object SmallStructure
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 10
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER VEHICLE
  CommandSet = DozerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 100000
    BoredRange = 1000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
CommandButton Command_ConstructSmall
  Command = DOZER_CONSTRUCT
  Object = SmallStructure
End
CommandSet DozerSet
  1 = Command_ConstructSmall
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let computer_team = players.players[computer]
        .default_team
        .expect("the computer's team");
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    f(&mut list, &mut ctx, computer_team);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = oxide_hour_logic::object::new_object(list, ctx, template, Some(team), 0).unwrap();
    oxide_hour_logic::object::set_position(list, ctx, object, pos).unwrap();
    object
}

#[test]
fn a_completed_structure_changes_the_object_count_frame() {
    with_game(|list, ctx, team| {
        let dozer = spawn(list, ctx, b"Dozer", team, [500.0, 500.0, 0.0]);
        partition::update(list, ctx).unwrap();
        new_map(list, ctx).unwrap();
        let owner = {
            let team = &ctx.teams.teams[list.objects[dozer].team];
            ctx.teams.prototypes[team.prototype].owner
        };
        ctx.players.players[owner].money = 1_000;
        ctx.frame = 1;
        let button = ctx
            .commands
            .find_button(b"Command_ConstructSmall")
            .expect("the construct button");
        do_command_button_at_position(
            list,
            ctx,
            dozer,
            button,
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        let structure = (0..list.objects.len())
            .find(|&i| {
                i != dozer
                    && ctx.things.templates[list.objects[i].template].name == b"SmallStructure"
            })
            .expect("the structure under construction");
        assert_ne!(
            list.objects[structure].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0
        );
        let before = list.frame_object_count_changed;
        let mut completion_frame = None;
        for _ in 0..5000 {
            let frame = ctx.frame;
            update_objects(list, ctx).unwrap();
            if list.objects[structure].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
                completion_frame = Some(frame);
                break;
            }
        }
        let completion_frame = completion_frame.expect("the dozer finished the structure");
        assert!(
            completion_frame > before,
            "the structure completed on a later frame than the last object count change"
        );
        assert_eq!(
            list.frame_object_count_changed, completion_frame,
            "Player::onStructureConstructionComplete notifies the script engine on the completion frame"
        );
    });
}
