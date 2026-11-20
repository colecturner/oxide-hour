// `HealContain::update`/`doHeal`: a hurt unit is kept inside the pad and
// gets `maxHealth / framesForFullHeal` every frame; on the frame its stay
// reaches `framesForFullHeal` its health is set to max and it leaves
// through a door. `HealContain::isValidContainerFor` is `OpenContain`'s,
// so a full-health unit is refused by `canEnterObject` before it enters.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DEATH_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, health, max_health, BodyGlobals, DamageInfo};
use oxide_hour_logic::destroy::process_destroy_list;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::parking_place::{get_rally_point, set_rally_point};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::{partition, pathfind};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object HealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HealContain ModuleTag_Heal
    ContainMax = 10
    TimeForFullHeal = 1000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object HurtInfantry
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object WholeInfantry
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
    let team = ctx.players.players[1].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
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

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let frame = ctx.frame;
    pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// Walk the hurt unit in and return its `contained_by_frame`. The health
/// just before the entering frame is returned too, so the caller can check
/// that the unit was hurt on entry.
fn enter_hurt_unit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    unit: usize,
    pad: usize,
) -> (u32, f32) {
    let module = ai_module(list, unit);
    let source = CommandSource::Script;
    ai_enter(list, ctx, unit, module, pad, source).unwrap();
    let mut pre_entry_health = health(&list.objects[unit]);
    for _ in 0..900 {
        if list.objects[unit].contained_by.is_none() {
            pre_entry_health = health(&list.objects[unit]);
        }
        let frame = ctx.frame;
        step(list, ctx);
        if list.objects[unit].contained_by == Some(pad) {
            assert_eq!(list.objects[unit].contained_by_frame, frame);
            return (frame, pre_entry_health);
        }
    }
    panic!("the unit never entered the pad");
}

#[test]
fn hurt_infantry_enters_a_barracks_and_is_healed_per_frame() {
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"HealPad", [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"HurtInfantry", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let (entry_frame, pre_entry_health) = enter_hurt_unit(list, ctx, unit, pad);
        assert_eq!(pre_entry_health, 40.0);
        assert_eq!(list.objects[unit].contained_by, Some(pad));
        assert_eq!(list.objects[unit].contained_by_frame, entry_frame);
        // The AI enters in the Initial phase and this Normal-phase module
        // heals in the same frame: one update has been given.
        assert_eq!(max_health(&list.objects[unit]), 100.0);
        let per_frame = 100.0 / 30.0;
        assert!((health(&list.objects[unit]) - (40.0 + per_frame)).abs() < 1e-3);

        // Ten frames in all: the entry frame and nine more.
        for _ in 0..9 {
            step(list, ctx);
        }
        assert!((health(&list.objects[unit]) - (40.0 + 10.0 * per_frame)).abs() < 1e-3);
        assert_eq!(list.objects[unit].contained_by, Some(pad));
    });
}

#[test]
fn fully_healed_rider_is_ejected_at_frames_for_full_heal() {
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"HealPad", [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"HurtInfantry", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let (entry_frame, _) = enter_hurt_unit(list, ctx, unit, pad);
        // The entry frame healed once; run the remaining twenty-nine
        // frames of the stay.
        for _ in 0..29 {
            step(list, ctx);
        }
        assert_eq!(ctx.frame, entry_frame + 30);
        assert_eq!(list.objects[unit].contained_by, Some(pad));
        assert_eq!(health(&list.objects[unit]), 100.0);

        // The frame that reaches `framesForFullHeal` sets max health and
        // puts the rider out through the (art-less) ExitStart fallback.
        let pad_position = list.objects[pad].position;
        step(list, ctx);
        assert_eq!(list.objects[unit].contained_by, None);
        assert_eq!(list.objects[unit].contained_by_frame, 0);
        assert_eq!(health(&list.objects[unit]), 100.0);
        assert_eq!(list.objects[unit].position, pad_position);
        assert_ne!(list.objects[pad].module_conditions, 0);
    });
}

// `OpenContain::update` runs `monitorConditionChanges` for a HealContain
// too (reference/ea-OpenContain.cpp:200-218): when the pad's model
// condition changes, `redeployOccupants` puts every rider back at the next
// fire point, the pad's position when its art has none
// (`putObjAtNextFirePoint`). ShockWave's barracks heal their infantry; in
// sw7craft s5-air-vs-nuke a Ranger that walked on inside barracks 1162 was
// put back at its position at 18693, when the barracks' condition changed.
#[test]
fn a_heal_pads_changed_condition_puts_its_riders_back_at_its_position() {
    use oxide_hour_logic::art::condition_bit;
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"HealPad", [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"HurtInfantry", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();
        enter_hurt_unit(list, ctx, unit, pad);
        let pad_position = list.objects[pad].position;
        assert_eq!(list.objects[unit].position, pad_position);

        // A rider moved inside stays where it is while nothing changes.
        let away = [110.0, 112.0, 0.0];
        set_position(list, ctx, unit, away).unwrap();
        step(list, ctx);
        assert_eq!(list.objects[unit].contained_by, Some(pad));
        assert_eq!(list.objects[unit].position, away);

        // A new model condition on the pad redeploys it the next update.
        list.objects[pad].module_conditions |= condition_bit("ACTIVELY_CONSTRUCTING");
        step(list, ctx);
        assert_eq!(list.objects[unit].contained_by, Some(pad));
        assert_eq!(list.objects[unit].position, pad_position);

        // Seen once, the same condition does not redeploy again.
        set_position(list, ctx, unit, away).unwrap();
        step(list, ctx);
        assert_eq!(list.objects[unit].position, away);
    });
}

// A contain with no production exit is its object's exit interface
// (`Object::getObjectExitInterface`, reference/ea-Object.cpp:2559-2582), so
// `setRallyPoint` lands on `OpenContain::m_rallyPoint`, and a rider leaving
// by the exit path follows the end point twice and then that rally point
// (reference/ea-OpenContain.cpp:1024-1029, 1509-1513). Replay 05-01-50's
// stale tunnel exits at frames 7958-7997 head for the tunnel's rally point.
#[test]
fn rider_ejected_from_a_pad_with_a_rally_point_follows_it() {
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"HealPad", [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"HurtInfantry", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let rally = [160.0, 140.0, 0.0];
        assert!(set_rally_point(list, ctx, pad, rally));
        assert_eq!(get_rally_point(list, ctx, pad), Some(rally));

        enter_hurt_unit(list, ctx, unit, pad);
        for _ in 0..30 {
            step(list, ctx);
        }
        assert_eq!(list.objects[unit].contained_by, None);
        let module = ai_module(list, unit);
        let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
            unreachable!("an AI module");
        };
        let machine = state.machine.as_ref().unwrap();
        assert_eq!(machine.goal_path.len(), 3);
        assert_eq!(machine.goal_path[0], machine.goal_path[1]);
        assert_eq!(machine.goal_path[2], rally);
    });
}

#[test]
fn full_health_unit_is_not_accepted() {
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"HealPad", [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"WholeInfantry", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();
        assert_eq!(health(&list.objects[unit]), 100.0);

        let module = ai_module(list, unit);
        let source = CommandSource::Script;
        ai_enter(list, ctx, unit, module, pad, source).unwrap();
        for _ in 0..30 {
            step(list, ctx);
        }
        assert_eq!(list.objects[unit].contained_by, None);
        assert_eq!(list.objects[unit].contained_by_frame, 0);
        assert_eq!(health(&list.objects[unit]), 100.0);
        assert_eq!(list.objects[pad].module_conditions, 0);
    });
}

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == death)
            .expect("a death type"),
        source: None,
        amount: 2000.0,
        kill: false,
        status_type: 0,
    }
}

/// `OpenContain::onDie` reaches a `HealContain` too: its riders are put
/// back in the world at the pad instead of being destroyed with it. Without
/// the die path `destroy_object` would recursively destroy the rider.
#[test]
fn a_dying_heal_pad_puts_its_rider_back_in_the_world() {
    with_game(|list, ctx| {
        let pad = spawn(list, ctx, b"HealPad", [100.0, 100.0, 0.0]);
        let unit = spawn(list, ctx, b"HurtInfantry", [100.0, 105.0, 0.0]);
        partition::update(list, ctx).unwrap();

        enter_hurt_unit(list, ctx, unit, pad);
        // A few healing frames: the death is not the completion frame, so
        // the rider keeps the health it has before the pad dies.
        for _ in 0..4 {
            step(list, ctx);
        }
        let healed = health(&list.objects[unit]);
        assert!(healed > 40.0 && healed < 100.0);
        let pad_position = list.objects[pad].position;

        attempt_damage(list, ctx, pad, &lethal("NORMAL")).unwrap();
        assert_eq!(list.objects[unit].contained_by, None);
        assert_eq!(list.objects[unit].contained_by_frame, 0);
        assert_eq!(health(&list.objects[unit]), healed);
        assert_eq!(list.objects[unit].position, pad_position);

        process_destroy_list(list, ctx).unwrap();
        assert!(!list.is_live(pad));
        assert!(list.is_live(unit));
        assert_eq!(list.objects[unit].contained_by, None);
        assert_eq!(health(&list.objects[unit]), healed);
        assert_eq!(list.objects[unit].position, pad_position);
    });
}
