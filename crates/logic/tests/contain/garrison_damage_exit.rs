// `GarrisonContain::onBodyDamageStateChange`: entering REALLY_DAMAGED
// orders every rider out through its AI, unless the garrison stays
// garrisonable until destroyed; the building and its riders take no
// further damage from that order.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, health, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
GameData
  UnitDamagedThreshold = 0.5
  UnitReallyDamagedThreshold = 0.35
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object EnclosedBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object BunkerUntilDestroyed
  KindOf = STRUCTURE IMMOBILE GARRISONABLE_UNTIL_DESTROYED
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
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
        body: oxide_hour_logic::body::BodyGlobals::new(&data.global_data),
        minefield: oxide_hour_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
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

/// Order the rider into the building through `AIEnterState`, as a player
/// or script order does.
fn enter_garrison(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    building: usize,
    rider: usize,
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, building, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(building) {
            return;
        }
    }
    panic!("the rider did not enter the garrison");
}

/// Make the ground cell under a place impassable to a legs locomotor, as a
/// cliff cell is: `Pathfinder::validMovementTerrain` checks the cell's type.
fn set_ground_cell(list: &mut ObjectList, pos: [f32; 3], kind: pathfind::CellType) {
    let x = (pos[0] / pathfind::PATHFIND_CELL_SIZE_F).floor() as i32;
    let y = (pos[1] / pathfind::PATHFIND_CELL_SIZE_F).floor() as i32;
    let at = (x * (list.pathfinder.extent_hi[1] + 1) + y) as usize;
    list.pathfinder.cells[at].kind = kind;
}

fn contained_riders(list: &ObjectList, building: usize) -> Vec<usize> {
    let ModuleState::Garrison(state) = &list.objects[building]
        .modules
        .iter()
        .find(|m| matches!(m.state, ModuleState::Garrison(_)))
        .expect("a garrison")
        .state
    else {
        unreachable!("a garrison");
    };
    state.contain.contained.clone()
}

fn ai_state_is_exit(list: &ObjectList, object: usize) -> bool {
    let Some(module) = pathfind::ai_module(list, object) else {
        return false;
    };
    matches!(
        &list.objects[object].modules[module].state,
        ModuleState::Ai(ai)
            if ai
                .machine
                .as_ref()
                .is_some_and(|m| matches!(m.state, AiStateId::Exit { .. }))
    )
}

fn body_state(list: &ObjectList, object: usize) -> u8 {
    let module = list.objects[object].body.expect("a body");
    match &list.objects[object].modules[module].state {
        ModuleState::ActiveBody(body) => body.damage_state,
        _ => panic!("an active body"),
    }
}

fn damage_type(name: &str) -> usize {
    DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn death_type(name: &str) -> usize {
    DEATH_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a death type")
}

fn normal_info(amount: f32) -> DamageInfo {
    DamageInfo {
        damage_type: damage_type("SMALL_ARMS"),
        death_type: death_type("NORMAL"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    }
}

fn really_damage(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, building: usize) {
    // PRISTINE (1.00) -> DAMAGED (0.40) -> REALLY_DAMAGED (0.34).
    assert_eq!(
        body_state(list, building),
        oxide_hour_logic::body::BODY_PRISTINE
    );
    attempt_damage(list, ctx, building, &normal_info(60.0)).unwrap();
    assert_eq!(health(&list.objects[building]), 40.0);
    assert_eq!(
        body_state(list, building),
        oxide_hour_logic::body::BODY_DAMAGED
    );
    attempt_damage(list, ctx, building, &normal_info(6.0)).unwrap();
    assert_eq!(health(&list.objects[building]), 34.0);
    assert_eq!(
        body_state(list, building),
        oxide_hour_logic::body::BODY_REALLYDAMAGED
    );
}

#[test]
fn a_really_damaged_garrison_orders_its_riders_out_and_spares_them() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);
        assert_eq!(contained_riders(list, bunker), [rider]);

        really_damage(list, ctx, bunker);

        // The order is an ordinary AI exit: the rider is still contained
        // and alive, and its health is untouched.
        assert_eq!(list.objects[rider].contained_by, Some(bunker));
        assert_eq!(health(&list.objects[rider]), 100.0);
        assert!(ai_state_is_exit(list, rider));
    });
}

// The AI exit order above is the body's whole job; the following updates
// dispatch through `AIExitState` -> `is_exit_busy`/`exitObjectViaDoor` and
// the garrison's own door path takes the rider out.
#[test]
fn a_garrison_rider_leaves_after_the_exit_order() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);

        really_damage(list, ctx, bunker);
        assert!(ai_state_is_exit(list, rider));

        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(health(&list.objects[rider]), 100.0);
    });
}

// An enclosing garrison's rider is out of the world while held; its exit
// puts it back at the building's center, on the ground.
#[test]
fn an_enclosing_garrison_rider_leaves_on_the_ground() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(
            list,
            ctx,
            b"EnclosedBunker",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);
        // Put the building above the ground, as on a hill: the exit copies
        // its centre but takes the terrain's height there.
        set_position(list, ctx, bunker, [150.0, 100.0, 50.0]).unwrap();

        really_damage(list, ctx, bunker);
        assert!(ai_state_is_exit(list, rider));

        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None);
        assert_eq!(list.objects[rider].position, [150.0, 100.0, 0.0]);
        assert_eq!(health(&list.objects[rider]), 100.0);
    });
}

// A cliff bunker's own cell is not terrain the rider's locomotor can stand
// on. `GarrisonContain::exitObjectViaDoor` still lets it out, starting one
// major radius back along the building's orientation.
#[test]
fn a_garrison_rider_leaves_when_its_container_is_not_standable() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(
            list,
            ctx,
            b"EnclosedBunker",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);
        set_ground_cell(list, [150.0, 100.0, 0.0], pathfind::CellType::Cliff);

        really_damage(list, ctx, bunker);
        assert!(ai_state_is_exit(list, rider));

        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[rider].contained_by.is_none() {
                break;
            }
        }
        assert_eq!(list.objects[rider].contained_by, None);
        // Major radius 20, orientation 0: one step back is (150 - 20, 100).
        assert_eq!(list.objects[rider].position, [130.0, 100.0, 0.0]);
        assert_eq!(health(&list.objects[rider]), 100.0);
    });
}

#[test]
fn a_damaged_but_not_really_damaged_garrison_keeps_its_riders() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);

        attempt_damage(list, ctx, bunker, &normal_info(50.0)).unwrap();
        assert_eq!(health(&list.objects[bunker]), 50.0);
        assert_eq!(
            body_state(list, bunker),
            oxide_hour_logic::body::BODY_DAMAGED
        );
        assert_eq!(contained_riders(list, bunker), [rider]);
        assert!(!ai_state_is_exit(list, rider));
    });
}

#[test]
fn a_garrisonable_until_destroyed_building_keeps_its_riders_when_really_damaged() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(
            list,
            ctx,
            b"BunkerUntilDestroyed",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [150.0, 100.0, 0.0]);
        enter_garrison(list, ctx, bunker, rider);

        really_damage(list, ctx, bunker);
        assert_eq!(contained_riders(list, bunker), [rider]);
        assert_eq!(health(&list.objects[rider]), 100.0);
        assert!(!ai_state_is_exit(list, rider));
    });
}

#[test]
fn an_empty_garrison_really_damaged_is_unchanged() {
    with_game(|list, ctx, human, computer| {
        let _ = (human, computer);
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bunker = spawn(list, ctx, b"Bunker", computer_team, [150.0, 100.0, 0.0]);

        really_damage(list, ctx, bunker);
        assert!(contained_riders(list, bunker).is_empty());
        update_objects(list, ctx).unwrap();
        assert_eq!(health(&list.objects[bunker]), 34.0);
        assert!(!list.objects[bunker].effectively_dead);
    });
}
