// `ParachuteContain::onRemoving`'s AI branch: a skirmish AI's rider hunts as
// it lands; another player's rider leaves through the transport producer's
// spawn-rally exit when it has one, and otherwise idles where it landed. The
// water and impassable deaths come after that order, as in EA.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
};
use iron_dunes_logic::pathfind::{self, CellType, PATHFIND_CELL_SIZE_F};
use iron_dunes_logic::player::{AiKind, NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Rider
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Chute
  KindOf = PARACHUTE UNATTACKABLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
Object Transport
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object RallyFactory
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:20 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
    UseSpawnRallyPoint = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PlainFactory
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:20 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
    UseSpawnRallyPoint = No
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// Two players: the first is a skirmish AI, as `ForceSkirmishAI` makes a
/// computer player, and the second is the local human.
fn with_game<F>(terrain: bool, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("Computer", false), ("Human", true)] {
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
        force_skirmish_ai: true,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = terrain.then(|| Terrain::new(&height_map, &[], false));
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
        frame: 40,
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
        terrain: terrain.as_ref(),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
    team: Option<usize>,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn parachute_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParachuteContain(_)))
        .expect("a parachute module")
}

/// A chute holding a rider at the same spot, as `addToContain` would leave
/// them; the release itself goes through `Object::onDestroy`'s damage path.
fn airborne_pair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pos: [f32; 3],
    team: Option<usize>,
) -> (usize, usize) {
    let chute = spawn(list, ctx, b"Chute", pos, team);
    let rider = spawn(list, ctx, b"Rider", pos, team);
    let module = parachute_module(list, chute);
    let frame = ctx.frame;
    let ModuleState::ParachuteContain(p) = &mut list.objects[chute].modules[module].state else {
        unreachable!("a parachute module")
    };
    p.rider = Some(rider);
    list.objects[rider].contained_by = Some(chute);
    list.objects[rider].contained_by_frame = frame;
    (chute, rider)
}

/// `Object::onDestroy`'s damage path to `ParachuteContain::onDie`, which
/// releases the rider through `onRemoving`.
fn release(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    chute: usize,
) -> std::io::Result<()> {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "UNRESISTABLE")
            .expect("the unresistable damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|&name| name == "NORMAL")
            .expect("the normal death type"),
        source: None,
        amount: 1000.0,
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, chute, &info)
}

fn last_ai(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn state_of(list: &ObjectList, object: usize) -> &AiStateId {
    &last_ai(list, object)
        .machine
        .as_ref()
        .expect("a state machine")
        .state
}

fn player_with_kind(ctx: &NewObjectContext<'_>, kind: AiKind) -> usize {
    ctx.players
        .players
        .iter()
        .position(|p| p.ai.as_ref().is_some_and(|ai| ai.kind == kind))
        .expect("a player with that AI")
}

/// A skirmish computer's rider hunts on release, `aiHunt(CMD_FROM_AI)`.
#[test]
fn a_skirmish_riders_release_orders_a_hunt() {
    with_game(false, |list, ctx| {
        let skirmish = player_with_kind(ctx, AiKind::Skirmish);
        let team = ctx.players.players[skirmish].default_team;
        let (chute, rider) = airborne_pair(list, ctx, [100.0, 100.0, 0.0], team);

        release(list, ctx, chute).unwrap();

        assert!(matches!(state_of(list, rider), AiStateId::Hunt(_)));
        assert!(!matches!(state_of(list, rider), AiStateId::Idle));
        assert_eq!(last_ai(list, rider).last_command_source, CommandSource::Ai);
    });
}

/// The `UseSpawnRallyPoint = Yes` producer's exit: the rider is moved to its
/// `UnitCreatePoint` (the building is at 200,200, so the world point is
/// 210,220,0) and follows its natural rally point.
#[test]
fn a_released_rider_uses_its_transport_producers_spawn_rally_exit() {
    with_game(false, |list, ctx| {
        let human = ctx.players.local;
        let team = ctx.players.players[human].default_team;
        let factory = spawn(list, ctx, b"RallyFactory", [200.0, 200.0, 0.0], team);
        set_orientation(list, ctx, factory, 0.0).unwrap();
        let transport = spawn(list, ctx, b"Transport", [180.0, 180.0, 100.0], team);
        let (chute, rider) = airborne_pair(list, ctx, [100.0, 100.0, 0.0], team);
        list.objects[transport].producer = list.objects[factory].id;
        list.objects[rider].producer = list.objects[transport].id;
        let drop = list.objects[rider].position;

        release(list, ctx, chute).unwrap();

        assert_ne!(list.objects[rider].position, drop);
        assert_eq!(list.objects[rider].position, [210.0, 220.0, 0.0]);
        assert!(matches!(state_of(list, rider), AiStateId::FollowPath(_)));
    });
}

#[test]
fn without_a_spawn_rally_exit_a_released_rider_becomes_idle() {
    with_game(false, |list, ctx| {
        let human = ctx.players.local;
        let team = ctx.players.players[human].default_team;
        let factory = spawn(list, ctx, b"PlainFactory", [200.0, 200.0, 0.0], team);
        let transport = spawn(list, ctx, b"Transport", [180.0, 180.0, 100.0], team);
        let (chute, rider) = airborne_pair(list, ctx, [100.0, 100.0, 0.0], team);
        list.objects[transport].producer = list.objects[factory].id;
        list.objects[rider].producer = list.objects[transport].id;

        release(list, ctx, chute).unwrap();

        assert!(matches!(state_of(list, rider), AiStateId::Idle));
        assert_eq!(last_ai(list, rider).last_command_source, CommandSource::Ai);
        // Idle does not move it: it stays where it landed, not at the
        // producer's exit.
        assert_eq!(list.objects[rider].position, [100.0, 100.0, 0.0]);
    });
}

/// `ParachuteContain::onRemoving` kills a rider on impassable ground after
/// the AI order is given, so the same no-rally rider still dies there.
#[test]
fn an_impassable_landing_still_kills_the_released_rider() {
    with_game(true, |list, ctx| {
        let human = ctx.players.local;
        let team = ctx.players.players[human].default_team;
        let (chute, rider) = airborne_pair(list, ctx, [100.0, 100.0, 0.0], team);
        let [extent_x, extent_y] = list.pathfinder.extent_hi;
        let cell_x = (100.0 / PATHFIND_CELL_SIZE_F) as i32;
        let cell_y = (100.0 / PATHFIND_CELL_SIZE_F) as i32;
        let at = (cell_x * (extent_y + 1) + cell_y) as usize;
        assert!(cell_x <= extent_x && cell_y <= extent_y);
        assert_eq!(
            list.pathfinder.cells[at].kind,
            CellType::Clear,
            "the landing cell starts clear"
        );
        list.pathfinder.cells[at].kind = CellType::Impassable;

        release(list, ctx, chute).unwrap();

        assert!(matches!(state_of(list, rider), AiStateId::Idle));
        assert!(list.objects[rider].effectively_dead);
    });
}

/// `PhysicsBehavior::onCollide` with the ground tells a contained object's
/// container (reference/ea-PhysicsUpdate.cpp:1179-1187): a rider whose
/// physics lands collides its opened chute with the ground, and
/// `ParachuteContain::onCollide` empties and kills the chute.
#[test]
fn a_landing_rider_collides_its_chute_with_the_ground() {
    with_game(true, |list, ctx| {
        let human = ctx.players.local;
        let team = ctx.players.players[human].default_team;
        let (chute, rider) = airborne_pair(list, ctx, [100.0, 100.0, 0.0], team);
        let module = parachute_module(list, chute);
        let ModuleState::ParachuteContain(p) = &mut list.objects[chute].modules[module].state
        else {
            unreachable!("a parachute module")
        };
        p.opened = true;
        p.start_z = 100.0;
        for module in &mut list.objects[rider].modules {
            if let ModuleState::Physics(physics) = &mut module.state {
                // Not its first update, which would take the flag afresh.
                physics.flags |= iron_dunes_logic::physics::WAS_AIRBORNE_LAST_FRAME
                    | iron_dunes_logic::physics::UPDATE_EVER_RUN;
            }
        }

        // A new object's physics first updates on the next frame.
        for _ in 0..2 {
            iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
            ctx.frame += 1;
        }

        assert!(list.objects[chute].effectively_dead, "the chute is killed");
        assert_eq!(list.objects[rider].contained_by, None, "the rider is out");
    });
}

/// `PhysicsBehavior::update` asks `calcSleepTime` after `onCollide`: the
/// landing rider that `positionRider` lifts off the ground as its chute
/// lets go stays awake to fall, instead of sleeping where it landed. Retail
/// crafted f4: Ranger 3732's physics lands at frame 20883 and runs again at
/// 20884, which keeps the update heap's order.
#[test]
fn a_rider_lifted_off_the_ground_on_landing_stays_awake() {
    with_game(true, |list, ctx| {
        let human = ctx.players.local;
        let team = ctx.players.players[human].default_team;
        let (chute, rider) = airborne_pair(list, ctx, [100.0, 100.0, 0.0], team);
        let module = parachute_module(list, chute);
        let ModuleState::ParachuteContain(p) = &mut list.objects[chute].modules[module].state
        else {
            unreachable!("a parachute module")
        };
        p.opened = true;
        p.start_z = 100.0;
        let physics = list.objects[rider]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Physics(_)))
            .expect("a physics module");
        if let ModuleState::Physics(p) = &mut list.objects[rider].modules[physics].state {
            p.flags |= iron_dunes_logic::physics::WAS_AIRBORNE_LAST_FRAME
                | iron_dunes_logic::physics::UPDATE_EVER_RUN;
        }

        iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
        ctx.frame += 1;
        // The chute's update keeps the rider's offset from its bones: lift
        // him so that the release puts him above the ground.
        let ModuleState::ParachuteContain(p) = &mut list.objects[chute].modules[module].state
        else {
            unreachable!("a parachute module")
        };
        p.rider_attach_offset = [0.0, 0.0, 5.0];
        let at = list.objects[chute].position;
        set_position(list, ctx, rider, at).unwrap();
        iron_dunes_logic::frame::update_objects(list, ctx).unwrap();

        assert_eq!(list.objects[rider].contained_by, None, "the rider is out");
        assert!(
            list.objects[rider].position[2] > 0.0,
            "lifted off the ground"
        );
        let next = list.objects[rider].modules[physics]
            .update
            .expect("an update module")
            .next_call_frame();
        assert_eq!(next, ctx.frame, "the rider's physics runs next frame");
    });
}

/// `OpenContain::removeFromContainViaIterator` erases the rider before
/// `ParachuteContain::onRemoving`, so its `positionRider` finds the chute
/// empty and `updateOffsetsFromBones` keeps the rider's attach offset from
/// the last update: the released rider goes to the chute plus that offset.
#[test]
fn a_released_rider_keeps_the_last_updates_attach_offset() {
    with_game(false, |list, ctx| {
        let human = ctx.players.local;
        let team = ctx.players.players[human].default_team;
        let (chute, rider) = airborne_pair(list, ctx, [100.0, 100.0, 0.0], team);
        let module = parachute_module(list, chute);
        let ModuleState::ParachuteContain(p) = &mut list.objects[chute].modules[module].state
        else {
            unreachable!("a parachute module")
        };
        p.rider_attach_offset = [3.0, 4.0, 5.0];

        release(list, ctx, chute).unwrap();

        assert_eq!(list.objects[rider].position, [103.0, 104.0, 5.0]);
    });
}

/// `ParachuteContain::onContaining` puts its rider in the `FREEFALL`
/// condition state (`clearAndSetModelConditionState(PARACHUTING,
/// FREEFALL)`) before `positionRider` looks up his `PARA_MAN` bone, and
/// `onRemoving` clears both `FREEFALL` and `PARACHUTING` after placing him.
#[test]
fn a_contained_rider_falls_in_freefall_art_and_leaves_it_on_release() {
    with_game(false, |list, ctx| {
        let human = ctx.players.local;
        let team = ctx.players.players[human].default_team;
        let pos = [100.0, 100.0, 50.0];
        let chute = spawn(list, ctx, b"Chute", pos, team);
        let rider = spawn(list, ctx, b"Rider", pos, team);
        let module = parachute_module(list, chute);
        let bit = iron_dunes_logic::art::condition_bit;

        iron_dunes_logic::parachute::add_to_contain(list, ctx, chute, module, rider).unwrap();

        let c = list.objects[rider].module_conditions;
        assert_ne!(c & bit("FREEFALL"), 0);
        assert_eq!(c & bit("PARACHUTING"), 0);

        release(list, ctx, chute).unwrap();

        let c = list.objects[rider].module_conditions;
        assert_eq!(c & (bit("FREEFALL") | bit("PARACHUTING")), 0);
    });
}
