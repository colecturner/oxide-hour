// `ParachuteContain::onRemoving` and `onDie` wake the rider's physics with
// EA's zero-force `applyForce`, so a sleeping rider starts falling at once.
// `onDie` first releases the rider through the normal removal path and then
// applies the same zero force again after setting free-fall; these tests only
// observe the wake, so they cannot tell the two calls apart.
//
// `ParachuteContain::update` starts with `OpenContain::update`, whose
// `monitorConditionChanges` redeploys the rider on a change of the chute's
// art: without `FIREPOINT` bones the rider goes to the chute's position.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::art::condition_bit;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::physics::{ALLOW_TO_FALL, IS_IN_FREEFALL};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::{Phase, UpdateRef, UPDATE_SLEEP_NONE};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Rider
  KindOf = INFANTRY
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
Object OpenChute
  KindOf = PARACHUTE UNATTACKABLE
  Behavior = ParachuteContain ModuleTag_Contain
    AllowInsideKindOf = INFANTRY
    AllowNeutralInside = Yes
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
        terrain: None,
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
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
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

fn physics_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module")
}

/// A chute holding a rider, both high enough that `onDie` takes the
/// airborne branch.
fn airborne_pair(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> (usize, usize) {
    let chute = spawn(list, ctx, b"Chute", [100.0, 100.0, 300.0]);
    let rider = spawn(list, ctx, b"Rider", [100.0, 100.0, 300.0]);
    let module = parachute_module(list, chute);
    let ModuleState::ParachuteContain(p) = &mut list.objects[chute].modules[module].state else {
        unreachable!("a parachute module")
    };
    p.rider = Some(rider);
    list.objects[rider].contained_by = Some(chute);
    list.objects[rider].contained_by_frame = ctx.frame;
    (chute, rider)
}

/// Sleep the rider's physics far beyond the frame under test.
fn sleep_physics(list: &mut ObjectList, ctx: &NewObjectContext<'_>, rider: usize) {
    let module = physics_module(list, rider);
    let phase = list.objects[rider].modules[module]
        .update_phase(&ctx.things.templates[list.objects[rider].template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef {
            object: rider,
            module,
        },
        ctx.frame,
        1000,
        phase,
    );
    assert_eq!(
        list.objects[rider].modules[module]
            .update
            .unwrap()
            .next_call_frame(),
        ctx.frame + 1000
    );
}

fn assert_physics_woke(list: &ObjectList, ctx: &NewObjectContext<'_>, rider: usize) {
    let module = physics_module(list, rider);
    let update = list.objects[rider].modules[module].update.unwrap();
    assert_eq!(update.next_call_frame(), ctx.frame + UPDATE_SLEEP_NONE);
    assert_eq!(update.phase(), Phase::Physics as u32);
}

#[test]
fn releasing_a_rider_wakes_its_sleeping_physics() {
    with_game(|list, ctx| {
        let (_chute, rider) = airborne_pair(list, ctx);
        sleep_physics(list, ctx, rider);

        // `Object::onDestroy` takes the rider out of its chute.
        destroy_object(list, ctx, rider).unwrap();

        assert_physics_woke(list, ctx, rider);
        let module = physics_module(list, rider);
        let ModuleState::Physics(physics) = &list.objects[rider].modules[module].state else {
            unreachable!("a physics module")
        };
        assert_ne!(physics.flags & ALLOW_TO_FALL, 0);
    });
}

#[test]
fn a_dying_chute_wakes_its_falling_riders_physics() {
    with_game(|list, ctx| {
        let (chute, rider) = airborne_pair(list, ctx);
        sleep_physics(list, ctx, rider);

        // The rider is observably awake and in free-fall after the chute
        // dies; the wake comes from `onRemoving` and `onDie` both applying
        // EA's zero force, which this test cannot distinguish.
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
        attempt_damage(list, ctx, chute, &info).unwrap();

        assert_physics_woke(list, ctx, rider);
        let module = physics_module(list, rider);
        let ModuleState::Physics(physics) = &list.objects[rider].modules[module].state else {
            unreachable!("a physics module")
        };
        assert_ne!(physics.flags & ALLOW_TO_FALL, 0);
        assert_ne!(physics.flags & IS_IN_FREEFALL, 0);
    });
}

#[test]
fn a_change_of_the_chutes_art_redeploys_its_rider_to_the_chute() {
    with_game(|list, ctx| {
        let (chute, rider) = airborne_pair(list, ctx);
        // Without an AI the chute never positions its rider itself.
        set_position(list, ctx, rider, [130.0, 70.0, 300.0]).unwrap();
        list.objects[chute].module_conditions |= condition_bit("DOOR_1_OPENING");

        frame::update_objects(list, ctx).unwrap();

        let [x, y, _] = list.objects[rider].position;
        let [cx, cy, _] = list.objects[chute].position;
        assert_eq!((x, y), (cx, cy));
    });
}

/// `ActionManager::canEnterObject` asks `ParachuteContain::isValidContainerFor`
/// (`ParachuteContain.cpp:238-261`): an empty chute takes infantry it lets
/// inside, whatever their transport slots, and one holding a rider takes
/// nobody else.
#[test]
fn an_empty_chute_can_be_entered_and_an_occupied_one_cannot() {
    use iron_dunes_logic::ai::guard::can_enter_object;
    use iron_dunes_logic::module::CommandSource;
    with_game(|list, ctx| {
        let chute = spawn(list, ctx, b"OpenChute", [100.0, 100.0, 0.0]);
        let first = spawn(list, ctx, b"Rider", [120.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Rider", [80.0, 100.0, 0.0]);
        let can_enter = |list: &ObjectList, ctx: &NewObjectContext<'_>, rider| {
            can_enter_object(list, ctx, rider, chute, CommandSource::Player, false).unwrap()
        };
        assert!(can_enter(list, ctx, first));
        let module = parachute_module(list, chute);
        iron_dunes_logic::parachute::add_to_contain(list, ctx, chute, module, first).unwrap();
        assert!(!can_enter(list, ctx, second));
    });
}
