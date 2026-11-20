//! `AIUpdateInterface::doPathfind` looks up its requested victim and calls
//! `computeAttackPath(pathfinder, victim, &m_requestedDestination)`
//! (`reference/ea-AIUpdate.cpp:441-446`). When the victim is gone the
//! pointer is null but the position is not, so `computeAttackPath` does not
//! give up (`:1815-1819`): it searches for a place in range of the requested
//! destination, at the ground's height (`:1853-1866, 1924-1927`). In
//! 00-03-45 at frame 11673, three Scorpions' attack paths were queued for a
//! GLA arms dealer that had since become a rebuild hole; retail's attack
//! searches took 1028 cells where the port's fallback ordinary paths to the
//! dealer's position took 2425.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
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
Locomotor Legs
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Object Shooter
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Victim
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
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
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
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
    let own = players.players[1].default_team.unwrap();
    let theirs = players.players[0].default_team.unwrap();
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
    f(&mut list, &mut ctx, own, theirs);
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
    oxide_hour_logic::object::set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

#[test]
fn an_attack_path_for_a_gone_victim_heads_for_its_position() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [155.0, 155.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [455.0, 155.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let victim_id = list.objects[victim].id;
        let destination = list.objects[victim].position;
        // The victim dies with the shooter's attack path still queued.
        oxide_hour_logic::destroy::destroy_object(list, ctx, victim).unwrap();
        oxide_hour_logic::destroy::process_destroy_list(list, ctx).unwrap();
        assert!(list.find(victim_id).is_none(), "the victim is gone");

        let module = ai_module(list, shooter);
        match &mut list.objects[shooter].modules[module].state {
            ModuleState::Ai(ai) => {
                ai.waiting_for_path = true;
                ai.is_attack_path = true;
                ai.requested_victim = victim_id;
                ai.requested_destination = destination;
            }
            _ => unreachable!("an AI module"),
        }
        let shooter_id = list.objects[shooter].id;
        list.pathfinder.queue.push(shooter_id);
        pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();

        let ai = ai_state(list, shooter);
        assert!(
            ai.is_attack_path,
            "the position's attack search found a place to fire from"
        );
        let path = ai.path.as_ref().expect("an attack path to the position");
        let last = path.nodes[path.last().expect("a node")].position;
        let dist = ((last[0] - destination[0]).powi(2) + (last[1] - destination[1]).powi(2)).sqrt();
        assert!(
            dist <= 100.0,
            "the path ends within the gun's range of the position: {last:?}"
        );
        assert!(
            dist > 30.0,
            "it stops short of the position, not an ordinary path onto it: {last:?}"
        );
    });
}
