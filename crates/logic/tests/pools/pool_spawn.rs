// `SpawnBehavior`'s produced spawner: its initial burst leaves through
// the structure that produced it, then the remaining slaves bud.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::spawn::Spawn;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 40 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Shed
  KindOf = STRUCTURE IMMOBILE
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Mob
  KindOf = INFANTRY NO_COLLIDE
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 2
    SpawnTemplateName = Member
    InitialBurst = 2
    ExitByBudding = Yes
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 5000
    InitialBurst = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Member
  Geometry = CYLINDER
  GeometryMajorRadius = 2
End
";

/// A three-player game with no build lists or map objects.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames: usize) {
    for _ in 0..frames {
        update_objects(list, ctx).unwrap();
    }
}

fn spawn_of(list: &ObjectList, object: usize) -> &Spawn {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn),
            _ => None,
        })
        .expect("a SpawnBehavior")
}

/// A `Mob` whose producer is `producer`, at `position`.
fn make_mob(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    producer: usize,
    team: usize,
    position: [f32; 3],
) -> usize {
    let mob = new_object(list, ctx, template(ctx, b"Mob"), Some(team), 0).unwrap();
    set_position(list, ctx, mob, position).unwrap();
    list.objects[mob].producer = list.objects[producer].id;
    mob
}

#[test]
fn a_produced_spawners_initial_burst_leaves_through_its_producers_exit() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let barracks = new_object(list, ctx, template(ctx, b"Barracks"), Some(team), 0).unwrap();
        set_position(list, ctx, barracks, [100.0, 100.0, 0.0]).unwrap();
        let mob = make_mob(list, ctx, barracks, team, [200.0, 200.0, 0.0]);
        let mob_id = list.objects[mob].id;

        // A produced spawner's initial burst is due at the original's
        // produced boolean (1), so the first check does not make a slave.
        run(list, ctx, 2);
        assert!(spawn_of(list, mob).spawn_ids.is_empty());
        assert_eq!(spawn_of(list, mob).replacement_times, [1, 1]);

        // Both burst slaves leave through the barracks' exit, not by
        // budding from the mob: the create point is 40 east of the
        // barracks. The burst counts down once for each of them.
        run(list, ctx, 15);
        assert_eq!(spawn_of(list, mob).spawn_ids.len(), 2);
        assert_eq!(spawn_of(list, mob).initial_burst_countdown, 0);
        assert_eq!(spawn_of(list, mob).spawn_count, 2);
        assert!(spawn_of(list, mob).replacement_times.is_empty());
        for id in spawn_of(list, mob).spawn_ids.clone() {
            let slave = list.find(id).unwrap();
            assert_eq!(list.objects[slave].producer, mob_id);
            assert_eq!(list.objects[slave].position, [140.0, 100.0, 0.0]);
        }
    });
}

#[test]
fn a_spawner_made_after_frame_zero_does_not_burst_on_its_first_check() {
    with_game(|list, ctx, human| {
        // Make the mob at frame 1, so its first spawn check is at a frame
        // greater than zero. A produced spawner's replacement time is the
        // original's produced boolean (1), so it cannot spawn then; the old
        // zero would satisfy `frame > time` and burst at once.
        run(list, ctx, 1);
        assert_eq!(ctx.frame, 1);
        let team = ctx.players.players[human].default_team.unwrap();
        let barracks = new_object(list, ctx, template(ctx, b"Barracks"), Some(team), 0).unwrap();
        set_position(list, ctx, barracks, [100.0, 100.0, 0.0]).unwrap();
        let mob = make_mob(list, ctx, barracks, team, [200.0, 200.0, 0.0]);

        run(list, ctx, 1);
        assert_eq!(spawn_of(list, mob).replacement_times, [1, 1]);
        assert!(
            spawn_of(list, mob).spawn_ids.is_empty(),
            "the first check at frame 1 does not make a burst slave"
        );

        run(list, ctx, 15);
        assert_eq!(spawn_of(list, mob).spawn_ids.len(), 2);
    });
}

#[test]
fn a_structure_producer_without_an_exit_falls_back_to_budding() {
    with_game(|list, ctx, human| {
        let team = ctx.players.players[human].default_team.unwrap();
        let shed = new_object(list, ctx, template(ctx, b"Shed"), Some(team), 0).unwrap();
        set_position(list, ctx, shed, [100.0, 100.0, 0.0]).unwrap();
        let mob = make_mob(list, ctx, shed, team, [200.0, 200.0, 0.0]);

        // The producer is a structure but has no exit: the original falls
        // through to budding, which puts each slave at the mob, and the
        // burst is not counted down.
        run(list, ctx, 17);
        assert_eq!(spawn_of(list, mob).spawn_ids.len(), 2);
        assert_eq!(spawn_of(list, mob).initial_burst_countdown, 2);
        for id in spawn_of(list, mob).spawn_ids.clone() {
            let slave = list.find(id).unwrap();
            assert_eq!(list.objects[slave].position, [200.0, 200.0, 0.0]);
        }
    });
}
