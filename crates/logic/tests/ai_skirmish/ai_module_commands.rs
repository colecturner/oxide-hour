// `AIUpdateInterface::aiDoCommand` for the stock AI modules whose overrides
// fall through to it. A `HackInternetAIUpdate` keeps a command pending only
// in its `HACK_INTERNET` or `PACKING` state, so while its machine is idle
// its ordinary commands take the base path
// (reference/ea-HackInternetAIUpdate.cpp:129-153). A
// `RailedTransportAIUpdate` ignores player commands other than
// `AICMD_EXECUTE_RAILED_TRANSPORT` and `AICMD_EVACUATE`, neither of which is
// modelled, before the base path; its AI and script commands go through
// (reference/ea-RailedTransportAIUpdate.cpp:256-271). The base dispatch is
// reference/ea-AIUpdate.cpp:2626-2735. The Rust stops being replaced are the
// `Unsupported` gates in `MOVING_AI_MODULES` in
// crates/logic/src/ai/moving/mod.rs.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::{
    ai_attack_move_to_position, ai_enter, ai_follow_path, ai_move_to_position,
};
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiState, AiStateId, ChinookFlightStatus, CommandSource, ModuleState,
};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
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
Object ChinaInfantryHacker
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HackInternetAIUpdate ModuleTag_AI
    UnpackTime = 7300
    PackTime = 5133
    CashUpdateDelay = 2000
    CashUpdateDelayFast = 1800
    RegularCashAmount = 5
    VeteranCashAmount = 6
    EliteCashAmount = 8
    HeroicCashAmount = 10
    XpPerCashUpdate = 1
    PackUnpackVariationFactor = 0.5
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object ChinaRedguard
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
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object ChinaBigTrooper
  KindOf = INFANTRY
  TransportSlotCount = 3
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object ChinaForbiddenHacker
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HackInternetAIUpdate ModuleTag_AI
    ForbidPlayerCommands = Yes
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object ChinaTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object CivilianVehicleFerry
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = RailedTransportAIUpdate ModuleTag_AI
    PathPrefixName = Ferry
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ChinaFlightDeck
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = FlightDeckBehavior ModuleTag_AI
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object ChinaAssaultTransport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AssaultTransportAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object ChinaChinook
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object ChinaJet
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

/// A three-player game; the closure is handed player 1's (human) team on
/// level ground so the partition has cells to search.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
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
    let human_team = players.players[1]
        .default_team
        .expect("the human player's team");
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human_team);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state
}

fn machine(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiMachine {
    ai_state(list, object).machine.as_ref().expect("a machine")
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

fn set_attitude(list: &mut ObjectList, object: usize, attitude: i32) {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.attitude = attitude;
}

/// A player's ordinary commands to an idle hacker reach
/// `AIUpdateInterface::aiDoCommand`'s base dispatch: the machine clears,
/// the command's source is kept, and it enters the corresponding base
/// state.
#[test]
fn a_hackers_commands_take_the_base_path() {
    with_game(|list, ctx, team| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        let target = spawn(list, ctx, b"ChinaTransport", team, [300.0, 300.0, 0.0]);

        ai_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a player's move to a hacker takes the base path");
        assert_eq!(
            ai_state(list, hacker).last_command_source,
            CommandSource::Player
        );
        assert!(
            matches!(machine(list, hacker).state, AiStateId::MoveTo(_)),
            "{:?}",
            machine(list, hacker).state
        );

        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        ai_attack_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a player's attack move to a hacker takes the base path");
        assert_eq!(
            ai_state(list, hacker).last_command_source,
            CommandSource::Player
        );
        assert!(
            matches!(machine(list, hacker).state, AiStateId::AttackMoveTo(_)),
            "{:?}",
            machine(list, hacker).state
        );

        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        ai_enter(list, ctx, hacker, module, target, CommandSource::Player)
            .expect("a player's enter to a hacker takes the base path");
        assert_eq!(
            ai_state(list, hacker).last_command_source,
            CommandSource::Player
        );
        assert!(
            matches!(machine(list, hacker).state, AiStateId::Enter(_)),
            "{:?}",
            machine(list, hacker).state
        );

        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        ai_follow_path(
            list,
            ctx,
            hacker,
            module,
            vec![[200.0, 200.0, 0.0], [220.0, 220.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command to a hacker takes the base path");
        assert_eq!(
            ai_state(list, hacker).last_command_source,
            CommandSource::Player
        );
        assert!(
            matches!(machine(list, hacker).state, AiStateId::FollowPath(_)),
            "{:?}",
            machine(list, hacker).state
        );
    });
}

/// `RailedTransportAIUpdate::aiDoCommand` returns before the base command
/// for every player command other than `AICMD_EXECUTE_RAILED_TRANSPORT` and
/// `AICMD_EVACUATE`, neither of which is modelled: the machine, its goal
/// position and the last command source are left as they were. A script's
/// command still goes through to `AI_MOVE_TO`.
#[test]
fn a_railed_transport_ignores_player_commands_but_takes_script_commands() {
    with_game(|list, ctx, team| {
        let train = spawn(
            list,
            ctx,
            b"CivilianVehicleFerry",
            team,
            [100.0, 100.0, 0.0],
        );
        let module = ai_module(list, train);
        assert!(
            ai_state(list, train).railed.is_some(),
            "the template's railed transport state"
        );
        let target = spawn(list, ctx, b"ChinaTransport", team, [300.0, 300.0, 0.0]);
        let before_machine = machine(list, train).clone();
        let before_source = ai_state(list, train).last_command_source;

        ai_move_to_position(
            list,
            ctx,
            train,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a player's move to a railed transport");
        assert_eq!(
            machine(list, train),
            &before_machine,
            "a player's move leaves the railed transport's machine unchanged"
        );
        assert_eq!(
            ai_state(list, train).last_command_source,
            before_source,
            "a player's move leaves the railed transport's command source unchanged"
        );

        ai_attack_move_to_position(
            list,
            ctx,
            train,
            module,
            [240.0, 240.0, 0.0],
            CommandSource::Player,
        )
        .expect("a player's attack move to a railed transport");
        assert_eq!(
            machine(list, train),
            &before_machine,
            "a player's attack move leaves the railed transport's machine unchanged"
        );
        assert_eq!(
            ai_state(list, train).last_command_source,
            before_source,
            "a player's attack move leaves the command source unchanged"
        );

        ai_enter(list, ctx, train, module, target, CommandSource::Player)
            .expect("a player's enter to a railed transport");
        assert_eq!(
            machine(list, train),
            &before_machine,
            "a player's enter leaves the railed transport's machine unchanged"
        );

        ai_follow_path(
            list,
            ctx,
            train,
            module,
            vec![[200.0, 200.0, 0.0], [220.0, 220.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a player's path command to a railed transport");
        assert_eq!(
            machine(list, train),
            &before_machine,
            "a player's path command leaves the railed transport's machine unchanged"
        );
        assert_eq!(
            ai_state(list, train).last_command_source,
            before_source,
            "a player's path command leaves the command source unchanged"
        );

        ai_move_to_position(
            list,
            ctx,
            train,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        )
        .expect("a script's move to a railed transport takes the base path");
        assert_eq!(
            ai_state(list, train).last_command_source,
            CommandSource::Script
        );
        assert!(
            matches!(machine(list, train).state, AiStateId::MoveTo(_)),
            "{:?}",
            machine(list, train).state
        );
        assert_eq!(machine(list, train).goal_position, [200.0, 200.0, 0.0]);
    });
}

/// `FlightDeckBehavior` is an `AIUpdateInterface` whose `aiDoCommand`
/// records the order and never calls the base, so a move to position on a
/// stock airfield resets its designated command to `AICMD_NO_COMMAND` and
/// leaves the deck's machine alone instead of stopping.
#[test]
fn a_flight_deck_handles_its_own_move() {
    with_game(|list, ctx, team| {
        let deck = spawn(list, ctx, b"ChinaFlightDeck", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, deck);
        ai_move_to_position(
            list,
            ctx,
            deck,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a flight deck handles its own move to position");
        assert!(
            matches!(machine(list, deck).state, AiStateId::Idle),
            "{:?}",
            machine(list, deck).state
        );
        assert_eq!(
            ai_state(list, deck)
                .flight_deck
                .as_ref()
                .expect("a flight deck")
                .designated_command,
            None,
            "a move to position is AICMD_NO_COMMAND on a flight deck"
        );
    });
}

/// An assault transport's plain machine takes the base move after its
/// `aiDoCommand` reset, and a Chinook's own command intercept still lets an
/// ordinary move fall through to the base while its flight status is kept.
#[test]
fn assault_transport_takes_the_base_move_and_a_chinook_keeps_its_handling() {
    with_game(|list, ctx, team| {
        let assault = spawn(
            list,
            ctx,
            b"ChinaAssaultTransport",
            team,
            [100.0, 100.0, 0.0],
        );
        let module = ai_module(list, assault);
        ai_move_to_position(
            list,
            ctx,
            assault,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("an assault transport's move takes the base path");
        assert_eq!(
            ai_state(list, assault).last_command_source,
            CommandSource::Player
        );
        assert!(matches!(machine(list, assault).state, AiStateId::MoveTo(_)));
        assert_eq!(
            ai_state(list, assault).assault_transport,
            Some(Default::default()),
            "the player's command resets the transport's own state"
        );

        let chinook = spawn(list, ctx, b"ChinaChinook", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, chinook);
        ai_move_to_position(
            list,
            ctx,
            chinook,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a Chinook's ordinary move takes the base path");
        assert_eq!(
            ai_state(list, chinook).chinook,
            Some(ChinookFlightStatus::Flying)
        );
        assert_eq!(
            ai_state(list, chinook).last_command_source,
            CommandSource::Player
        );
        assert!(matches!(machine(list, chinook).state, AiStateId::MoveTo(_)));

        let jet = spawn(list, ctx, b"ChinaJet", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, jet);
        ai_move_to_position(
            list,
            ctx,
            jet,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a jet's ordinary move keeps its own intercept");
        assert!(
            ai_state(list, jet).jet.is_some(),
            "the jet state is kept by its own command handling"
        );
    });
}

/// `isAllowedToRespondToAiCommands` refuses every command but
/// `AICMD_MOVE_TO_POSITION_EVEN_IF_SLEEPING` to a computer player's
/// sleeping unit before any dispatch (`reference/ea-AIUpdate.cpp:2596-2624`).
/// `HackInternetAIUpdate::aiDoCommand` (`reference/ea-HackInternetAIUpdate.cpp:131`)
/// and `RailedTransportAIUpdate::aiDoCommand`
/// (`reference/ea-RailedTransportAIUpdate.cpp:260`) call it first, so an
/// enter from the AI or from a script leaves the machine and the command
/// source untouched.
#[test]
fn a_sleeping_computer_unit_ignores_enter_commands() {
    with_game(|list, ctx, _| {
        // `AI_SLEEP`, the attitude `AIUpdateInterface::isAllowedToRespondToAiCommands`
        // reads from the mood matrix.
        const AI_SLEEP: i32 = -2;
        ctx.players.players[2].player_type = PlayerType::Computer;
        let computer = ctx.players.players[2]
            .default_team
            .expect("the computer player's team");
        for (name, source) in [
            (b"ChinaInfantryHacker".as_slice(), CommandSource::Ai),
            (b"CivilianVehicleFerry".as_slice(), CommandSource::Script),
        ] {
            let unit = spawn(list, ctx, name, computer, [100.0, 100.0, 0.0]);
            let target = spawn(list, ctx, b"ChinaTransport", computer, [300.0, 300.0, 0.0]);
            let module = ai_module(list, unit);
            assert_eq!(ai_state(list, unit).attitude, 0);
            set_attitude(list, unit, AI_SLEEP);
            let before_machine = machine(list, unit).clone();
            let before_source = ai_state(list, unit).last_command_source;
            ai_enter(list, ctx, unit, module, target, source)
                .expect("a sleeping unit's enter is ignored");
            assert_eq!(
                machine(list, unit),
                &before_machine,
                "{}'s enter must leave the sleeping machine unchanged",
                String::from_utf8_lossy(name)
            );
            assert_eq!(
                ai_state(list, unit).last_command_source,
                before_source,
                "{}'s enter must leave the sleeping command source unchanged",
                String::from_utf8_lossy(name)
            );
        }
    });
}

/// `isAllowedToRespondToAiCommands` refuses a player's command to a module
/// with `ForbidPlayerCommands` before dispatch, while a script's command is
/// still taken (`reference/ea-AIUpdate.cpp:2596-2624`).
#[test]
fn a_forbidden_player_enter_is_ignored_but_a_scripts_is_not() {
    with_game(|list, ctx, team| {
        let forbidden = spawn(
            list,
            ctx,
            b"ChinaForbiddenHacker",
            team,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(list, ctx, b"ChinaTransport", team, [300.0, 300.0, 0.0]);
        let module = ai_module(list, forbidden);
        let before_machine = machine(list, forbidden).clone();
        let before_source = ai_state(list, forbidden).last_command_source;
        ai_enter(list, ctx, forbidden, module, target, CommandSource::Player)
            .expect("a player's enter to a forbidden unit is ignored");
        assert_eq!(
            machine(list, forbidden),
            &before_machine,
            "a player's enter leaves the forbidden machine unchanged"
        );
        assert_eq!(
            ai_state(list, forbidden).last_command_source,
            before_source,
            "a player's enter leaves the forbidden command source unchanged"
        );

        ai_enter(list, ctx, forbidden, module, target, CommandSource::Script)
            .expect("a script's enter to a forbidden unit takes the base path");
        assert_eq!(
            ai_state(list, forbidden).last_command_source,
            CommandSource::Script
        );
        assert!(
            matches!(machine(list, forbidden).state, AiStateId::Enter(_)),
            "{:?}",
            machine(list, forbidden).state
        );
    });
}

/// `AIEnterState::update` waits for a goal in the air only when its move
/// succeeded (`code == STATE_SUCCESS`, `reference/ea-AIStates.cpp:6354`).
/// A move with no path and none on the way fails, and the failure ends the
/// state even with the goal above the ground: the machine goes idle. In the
/// ShockWave w2 replay a tunnel defender's script enter lost its path to a
/// move out of the way and went idle at 13946.
#[test]
fn an_enter_whose_move_fails_goes_idle_with_its_goal_in_the_air() {
    with_game(|list, ctx, team| {
        let unit = spawn(list, ctx, b"ChinaRedguard", team, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"ChinaTransport", team, [300.0, 300.0, 20.0]);
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        ai_enter(list, ctx, unit, module, target, CommandSource::Script).unwrap();
        assert!(
            matches!(machine(list, unit).state, AiStateId::Enter(_)),
            "{:?}",
            machine(list, unit).state
        );
        // The path asked for was found and then lost (a move out of the
        // way's `onExit` destroys it), so none is held or coming.
        let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state else {
            unreachable!("an AI module")
        };
        state.waiting_for_path = false;
        state.path = None;
        update_objects(list, ctx).unwrap();
        assert!(
            matches!(machine(list, unit).state, AiStateId::Idle),
            "{:?}",
            machine(list, unit).state
        );
    });
}

/// `AIUpdateInterface::privateEnter` sets the machine's goal object before
/// `AI_ENTER` checks the capacity, and a full transport fails only that
/// `onEnter`: the unit goes idle with the transport still its machine's
/// goal object (`reference/ea-AIStates.cpp:6221-6230`), which a temporary
/// `AI_MOVE_TO` kept through the clear then heads for. In ShockWave crafted
/// b4 a team's `TEAM_LOAD_TRANSPORTS` sent eight infantry to a Troop
/// Crawler already full of its own, and their temporary moves repathed to it.
#[test]
fn an_enter_that_finds_the_transport_full_keeps_it_as_the_goal_object() {
    with_game(|list, ctx, team| {
        let unit = spawn(list, ctx, b"ChinaBigTrooper", team, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"ChinaTransport", team, [300.0, 300.0, 0.0]);
        let module = ai_module(list, unit);
        ai_enter(list, ctx, unit, module, target, CommandSource::Script).unwrap();
        assert!(
            matches!(machine(list, unit).state, AiStateId::Idle),
            "{:?}",
            machine(list, unit).state
        );
        assert_eq!(machine(list, unit).goal_object, list.objects[target].id);
        assert_eq!(machine(list, unit).goal_position, [300.0, 300.0, 0.0]);
    });
}
