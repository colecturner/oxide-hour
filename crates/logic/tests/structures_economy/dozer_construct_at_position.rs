//! `Object::doCommandButtonAtPosition`'s `DOZER_CONSTRUCT` branch:
//! `BuildAssistant::buildObjectNow` gives a dozer the construct task and
//! instantiates for every other constructor, leaving the starting
//! under-construction status for the dozer (or a matching AI build-list
//! entry) to clear. Object.cpp; BuildAssistant.cpp; AIPlayer.cpp.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button_at_position;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, DozerIdle, DozerPrimary, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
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
Object Builder
  KindOf = STRUCTURE IMMOBILE
  CommandSet = BuilderSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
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
CommandButton Command_ConstructNothing
  Command = DOZER_CONSTRUCT
End
CommandSet BuilderSet
  1 = Command_ConstructSmall
  2 = Command_ConstructNothing
End
CommandSet DozerSet
  1 = Command_ConstructSmall
  2 = Command_ConstructNothing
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
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

/// `Object::getControllingPlayer`: the source of the team's prototype.
fn controlling_player(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    let team = &ctx.teams.teams[list.objects[object].team];
    ctx.teams.prototypes[team.prototype].owner
}

fn dozer_state(list: &ObjectList, object: usize) -> &DozerIdle {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.dozer.as_ref().expect("a dozer's primary machine")
}

fn make_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    button: usize,
    pos: [f32; 3],
    command_source: CommandSource,
) {
    do_command_button_at_position(list, ctx, source, button, pos, command_source).unwrap();
}

/// The one structure of the button's template in the world, other than the
/// source object itself.
fn made_structure(list: &ObjectList, ctx: &NewObjectContext<'_>, source: usize) -> Option<usize> {
    let template = ctx.things.find_index(b"SmallStructure")?;
    (0..list.objects.len()).find(|&i| i != source && list.objects[i].template == template)
}

#[test]
fn a_script_order_to_a_dozer_constructs_through_completion() {
    with_game(|list, ctx, team| {
        let dozer = spawn(list, ctx, b"Dozer", team, [500.0, 500.0, 0.0]);
        partition::update(list, ctx).unwrap();
        new_map(list, ctx).unwrap();
        let before = list.objects.len();
        let dozer_id = list.objects[dozer].id;
        let owner = controlling_player(list, ctx, dozer);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        // `getMostRecentCommand` ignores a task ordered on frame 0; commands
        // in a real game arrive after the first update.
        ctx.frame = 1;

        make_at(
            list,
            ctx,
            dozer,
            button(ctx, b"Command_ConstructSmall"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        );

        // `buildObjectNow` takes the dozer branch: the structure is created
        // under construction with the dozer as producer and builder, one hit
        // point and no construction, and the dozer holds its build task.
        assert_eq!(list.objects.len(), before + 1);
        let made = made_structure(list, ctx, dozer).expect("the button's structure");
        assert!((list.objects[made].position[0] - 200.0).abs() < 0.001);
        assert!((list.objects[made].position[1] - 200.0).abs() < 0.001);
        assert_eq!(controlling_player(list, ctx, made), owner);
        assert_ne!(
            list.objects[made].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0,
            "the dozer's structure starts under construction"
        );
        assert_eq!(list.objects[made].construction_percent, 0.0);
        assert_eq!(
            (list.objects[made].producer, list.objects[made].builder),
            (dozer_id, dozer_id)
        );
        let task = dozer_state(list, dozer)
            .build_task
            .as_ref()
            .expect("the dozer takes the construct task");
        assert_eq!(task.target, list.objects[made].id);
        assert_eq!(ctx.players.players[owner].money, 990, "the dozer pays");

        // The dozer drives to its dock and finishes the structure; only then
        // is the under-construction status cleared.
        for _ in 0..5000 {
            update_objects(list, ctx).unwrap();
            if list.objects[made].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
                break;
            }
        }
        let made = list
            .find(list.objects[made].id)
            .expect("the completed structure");
        assert_eq!(
            list.objects[made].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0,
            "the dozer finished the structure"
        );
        assert_eq!(
            list.objects[made].construction_percent,
            CONSTRUCTION_COMPLETE
        );
        assert!((list.objects[made].position[0] - 200.0).abs() < 0.001);
        assert!((list.objects[made].position[1] - 200.0).abs() < 0.001);
        assert_eq!(controlling_player(list, ctx, made), owner);
    });
}

#[test]
fn a_player_order_from_a_non_dozer_instantiates_under_construction() {
    with_game(|list, ctx, team| {
        let builder = spawn(list, ctx, b"Builder", team, [100.0, 100.0, 0.0]);
        let dozer = spawn(list, ctx, b"Dozer", team, [500.0, 500.0, 0.0]);
        partition::update(list, ctx).unwrap();
        new_map(list, ctx).unwrap();
        let before = list.objects.len();
        let builder_id = list.objects[builder].id;
        let owner = controlling_player(list, ctx, builder);
        ctx.players.players[owner].money = 1_000;

        make_at(
            list,
            ctx,
            builder,
            button(ctx, b"Command_ConstructSmall"),
            [220.0, 200.0, 0.0],
            CommandSource::Player,
        );

        // `buildObjectNow`'s instant branch makes the structure with the
        // constructor as producer, but does not clear its starting
        // under-construction status: no dozer task and no matching AI build
        // list entry exists to finish it.
        assert_eq!(list.objects.len(), before + 1);
        let made = made_structure(list, ctx, builder).expect("the button's structure");
        assert!((list.objects[made].position[0] - 220.0).abs() < 0.001);
        assert!((list.objects[made].position[1] - 200.0).abs() < 0.001);
        assert_eq!(controlling_player(list, ctx, made), owner);
        assert_ne!(
            list.objects[made].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0,
            "the instant branch leaves the structure under construction"
        );
        assert_eq!(
            list.objects[made].construction_percent, CONSTRUCTION_COMPLETE,
            "new objects default to complete construction percent"
        );
        assert_eq!(list.objects[made].producer, builder_id);
        assert_eq!(list.objects[made].builder, INVALID_ID);
        assert_eq!(
            ctx.players.players[owner].money, 1_000,
            "the instant branch does not withdraw construction cost"
        );

        // A non-dozer constructor never takes the dozer's construct task.
        let d = dozer_state(list, dozer);
        assert!(d.build_task.is_none(), "no dozer build task was queued");
        assert_eq!(d.primary, DozerPrimary::Idle);
    });
}

#[test]
fn a_missing_thing_template_is_a_no_op() {
    with_game(|list, ctx, team| {
        let builder = spawn(list, ctx, b"Builder", team, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        new_map(list, ctx).unwrap();
        let before = list.objects.len();

        // `getThingTemplate()` may be null; `buildObjectNow` returns without
        // doing anything.
        make_at(
            list,
            ctx,
            builder,
            button(ctx, b"Command_ConstructNothing"),
            [300.0, 300.0, 0.0],
            CommandSource::Script,
        );

        assert_eq!(
            list.objects.len(),
            before,
            "the missing template is a no-op"
        );
        assert!(
            (0..list.objects.len()).all(|i| {
                list.objects[i].template != ctx.things.find_index(b"SmallStructure").unwrap()
                    || (list.objects[i].position[0] - 300.0).abs() > 0.001
            }),
            "nothing was made at the missing template's point"
        );
    });
}

#[test]
fn a_dozer_at_its_site_shows_the_scaffold_before_any_construction() {
    use iron_dunes_logic::art::{condition_bit, model_condition};
    with_game(|list, ctx, team| {
        let dozer = spawn(list, ctx, b"Dozer", team, [500.0, 500.0, 0.0]);
        partition::update(list, ctx).unwrap();
        new_map(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, dozer);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        ctx.frame = 1;
        make_at(
            list,
            ctx,
            dozer,
            button(ctx, b"Command_ConstructSmall"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        );
        let made = made_structure(list, ctx, dozer).expect("the button's structure");
        let made_id = list.objects[made].id;
        let awaiting = condition_bit("AWAITING_CONSTRUCTION");
        let scaffold =
            condition_bit("PARTIALLY_CONSTRUCTED") | condition_bit("ACTIVELY_BEING_CONSTRUCTED");
        assert_eq!(model_condition(list, ctx, made).unwrap(), awaiting);

        // `DozerActionMoveToActionPosState::update`: once the dozer is close
        // enough to its action position, the site is no longer awaiting
        // construction (`clearAndSetModelConditionFlags`), before the dozer,
        // still heading for its dock point, adds any percent. A supply
        // center's dock bones come from that scaffold model, not the
        // awaiting state's empty one.
        let mut scaffold_at_zero = false;
        for _ in 0..5000 {
            update_objects(list, ctx).unwrap();
            let made = list.find(made_id).expect("the structure");
            if list.objects[made].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
                break;
            }
            if list.objects[made].construction_percent == 0.0
                && model_condition(list, ctx, made).unwrap() == scaffold
            {
                scaffold_at_zero = true;
            }
        }
        assert!(
            scaffold_at_zero,
            "the dozer's arrival switches the site to the scaffold at zero percent"
        );
        // Completion clears all three construction conditions.
        let made = list.find(made_id).expect("the completed structure");
        assert_eq!(
            list.objects[made].construction_percent,
            CONSTRUCTION_COMPLETE
        );
        assert_eq!(
            model_condition(list, ctx, made).unwrap() & (awaiting | scaffold),
            0
        );
    });
}

#[test]
fn a_dozer_deleted_mid_build_leaves_the_scaffold_actively_being_constructed() {
    use iron_dunes_logic::art::{condition_bit, model_condition};
    use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
    with_game(|list, ctx, team| {
        let dozer = spawn(list, ctx, b"Dozer", team, [500.0, 500.0, 0.0]);
        partition::update(list, ctx).unwrap();
        new_map(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, dozer);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        ctx.frame = 1;
        make_at(
            list,
            ctx,
            dozer,
            button(ctx, b"Command_ConstructSmall"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        );
        let made_id = list.objects[made_structure(list, ctx, dozer).unwrap()].id;
        let scaffold =
            condition_bit("PARTIALLY_CONSTRUCTED") | condition_bit("ACTIVELY_BEING_CONSTRUCTED");
        let mut percent = 0.0;
        for _ in 0..5000 {
            update_objects(list, ctx).unwrap();
            percent = list.objects[list.find(made_id).unwrap()].construction_percent;
            if percent > 0.0 {
                break;
            }
        }
        assert!(percent > 0.0 && percent < 100.0, "part way built");

        // `DozerAIUpdate::onDelete` (ea-DozerAIUpdate.cpp:2242-2262) cancels
        // every pending task first, and `internalCancelTask` sets each
        // task's target to INVALID_ID; its second loop then finds no goal
        // object (`findObjectByID(INVALID_ID)` is null), so its clear of
        // `ACTIVELY_BEING_CONSTRUCTED` never runs. The clear in
        // `internalTaskCompleteOrCancelled` is commented out. The abandoned
        // site keeps both scaffold conditions.
        destroy_object(list, ctx, dozer).unwrap();
        process_destroy_list(list, ctx).unwrap();
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
        }
        let made = list.find(made_id).expect("the abandoned site");
        assert_eq!(list.objects[made].construction_percent, percent);
        assert_eq!(model_condition(list, ctx, made).unwrap(), scaffold);
    });
}
