// `ChinookAIUpdate::privateCombatDrop`'s player-target gate calls
// `ActionManager::canEnterObject(..., COMBATDROP_INTO)`
// (reference/ea-ChinookAIUpdate.cpp:1225-1245). Its aircraft/`FS_AIRFIELD`
// branch is the same special case as an ordinary enter
// (reference/ea-AIStates.cpp:579 asserts the same path): a deck-height
// aircraft at or below its carrier's deck is refused, as is one not above its
// own layer; an airfield of the same player then admits it only when its
// space is reserved or its template can reserve an available one
// (reference/ea-ParkingPlaceBehavior.cpp:222-230).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button_at_object;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Rotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
End
Object DropLifter
  KindOf = VEHICLE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MinDropHeight = 5
    NumRopes = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Airfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
    LandingDeckHeightOffset = 10
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object GarrisonBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 15
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object FactionBunker
  KindOf = STRUCTURE FS_BASE_DEFENSE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 15
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
CommandButton Command_CombatDrop
  Command = COMBATDROP
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.name.as_slice() == b"Computer")
        .expect("the named computer player");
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
    new_map(&mut list, &mut ctx).unwrap();
    for player in 0..ctx.players.players.len() {
        list.partition.reveal_map_for_player_permanently(player);
    }
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
}

fn set_enemies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Enemies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Enemies);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> AiStateId {
    let ModuleState::Ai(ai) = &list.objects[object].modules[ai_module(list, object)].state else {
        unreachable!("an AI module");
    };
    ai.machine.as_ref().expect("a state machine").state.clone()
}

fn goal_object(list: &ObjectList, object: usize) -> ObjectId {
    let ModuleState::Ai(ai) = &list.objects[object].modules[ai_module(list, object)].state else {
        unreachable!("an AI module");
    };
    ai.machine.as_ref().expect("a state machine").goal_object
}

fn order(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> std::io::Result<()> {
    let button = ctx
        .commands
        .find_button(b"Command_CombatDrop")
        .expect("a combat drop button");
    do_command_button_at_object(list, ctx, object, button, target, CommandSource::Player)
}

fn parking_module(list: &ObjectList, airfield: usize) -> usize {
    list.objects[airfield]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
        .expect("a parking place")
}

/// The parking place's own update builds its spaces; no art gives it bones,
/// so they sit on the airfield's transform.
fn build_parking(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    airfield: usize,
    module: usize,
) {
    for _ in 0..8 {
        update_objects(list, ctx).unwrap();
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state else {
            unreachable!("a parking place");
        };
        if state.got_info {
            return;
        }
    }
    panic!("the parking place never built its info");
}

fn airfield(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    pos: [f32; 3],
) -> (usize, usize) {
    let airfield = spawn(list, ctx, b"Airfield", team, pos);
    let module = parking_module(list, airfield);
    build_parking(list, ctx, airfield, module);
    (airfield, module)
}

fn parking_space(
    list: &mut ObjectList,
    airfield: usize,
    module: usize,
) -> &mut iron_dunes_logic::module::ParkingSpace {
    let ModuleState::ParkingPlace(state) = &mut list.objects[airfield].modules[module].state else {
        unreachable!("a parking place");
    };
    &mut state.spaces[0]
}

#[test]
fn a_player_drop_at_an_enemy_airfield_without_space_is_silently_refused() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let mine = team(ctx, human);
        let theirs = team(ctx, computer);
        let (enemy_airfield, module) = airfield(list, ctx, theirs, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 100.0, 100.0]);

        // No reserved space and none available: the airfield's only space is
        // held for an exit. The controlling-player check refuses first,
        // before any parking place is consulted.
        parking_space(list, enemy_airfield, module).reserved_for_exit = true;
        let before = ai_state(list, chinook);

        // `ai_combat_drop` returns Ok: the old stop is gone, and the refusal
        // leaves the AI machine untouched.
        order(list, ctx, chinook, enemy_airfield).expect("a combat drop command");
        assert_eq!(ai_state(list, chinook), before);
        assert_eq!(ai_state(list, chinook), AiStateId::Idle);
    });
}

#[test]
fn a_friendly_airfield_whose_space_holds_the_chinook_accepts_the_drop() {
    with_game(|list, ctx, human, _computer| {
        let mine = team(ctx, human);
        let (airfield, module) = airfield(list, ctx, mine, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 100.0, 100.0]);
        parking_space(list, airfield, module).object_in_space = list.objects[chinook].id;
        let before = ai_state(list, chinook);

        order(list, ctx, chinook, airfield).expect("a combat drop command");

        assert_ne!(ai_state(list, chinook), before);
        assert!(matches!(
            ai_state(list, chinook),
            AiStateId::ChinookMoveToBuilding(_)
        ));
        assert_eq!(goal_object(list, chinook), list.objects[airfield].id);
    });
}

#[test]
fn a_friendly_airfield_with_a_free_space_accepts_the_drop() {
    with_game(|list, ctx, human, _computer| {
        let mine = team(ctx, human);
        let (airfield, module) = airfield(list, ctx, mine, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 100.0, 100.0]);
        assert_eq!(
            parking_space(list, airfield, module).object_in_space,
            iron_dunes_logic::object::INVALID_ID
        );

        // A built, empty and unreserved space is available for a template
        // that does not reserve its door when queued.
        order(list, ctx, chinook, airfield).expect("a combat drop command");
        assert!(matches!(
            ai_state(list, chinook),
            AiStateId::ChinookMoveToBuilding(_)
        ));
        assert_eq!(goal_object(list, chinook), list.objects[airfield].id);
    });
}

#[test]
fn an_airfield_controlled_by_another_player_is_refused_even_with_space() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let mine = team(ctx, human);
        let theirs = team(ctx, computer);
        let (enemy_airfield, module) = airfield(list, ctx, theirs, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 100.0, 100.0]);

        // A free space would admit a same-player aircraft; the different
        // controlling player refuses it first.
        assert_eq!(
            parking_space(list, enemy_airfield, module).object_in_space,
            iron_dunes_logic::object::INVALID_ID
        );

        order(list, ctx, chinook, enemy_airfield).expect("a combat drop command");
        assert_eq!(ai_state(list, chinook), AiStateId::Idle);
    });
}

#[test]
fn a_deck_height_chinook_at_or_below_the_carrier_deck_is_refused() {
    with_game(|list, ctx, human, _computer| {
        let mine = team(ctx, human);
        let (airfield, module) = airfield(list, ctx, mine, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 100.0, 10.0]);
        parking_space(list, airfield, module).object_in_space = list.objects[chinook].id;
        list.objects[chinook].producer = list.objects[airfield].id;
        list.objects[chinook].status |= status_bit("DECK_HEIGHT_OFFSET");

        // `getCarrierDeckHeight() >= getPosition()->z` refuses the exact deck
        // height and anything below it, even with the space reserved.
        order(list, ctx, chinook, airfield).expect("a combat drop command");
        assert_eq!(ai_state(list, chinook), AiStateId::Idle);

        set_position(list, ctx, chinook, [100.0, 100.0, 11.0]).unwrap();
        order(list, ctx, chinook, airfield).expect("a combat drop command");
        assert!(matches!(
            ai_state(list, chinook),
            AiStateId::ChinookMoveToBuilding(_)
        ));
    });
}

#[test]
fn a_ground_building_still_uses_the_contain_and_faction_checks() {
    with_game(|list, ctx, human, _computer| {
        let mine = team(ctx, human);
        let neutral = team(ctx, 0);
        let chinook = spawn(list, ctx, b"DropLifter", mine, [100.0, 100.0, 100.0]);
        let bunker = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 300.0, 0.0]);

        // A non-faction building with a contain still takes the drop.
        order(list, ctx, chinook, bunker).expect("a combat drop command");
        assert!(matches!(
            ai_state(list, chinook),
            AiStateId::ChinookMoveToBuilding(_)
        ));
        assert_eq!(goal_object(list, chinook), list.objects[bunker].id);

        let second = spawn(list, ctx, b"DropLifter", mine, [150.0, 100.0, 100.0]);
        let faction = spawn(list, ctx, b"FactionBunker", neutral, [350.0, 300.0, 0.0]);
        order(list, ctx, second, faction).expect("a combat drop command");
        assert_eq!(ai_state(list, second), AiStateId::Idle);
    });
}
