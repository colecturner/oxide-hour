// `AIUpdateInterface::privateBusy` changes state through
// `getStateMachine()->setState(AI_BUSY)`
// (`reference/ea-AIUpdate.cpp:4026-4031`). `StateMachine::internalSetState`
// clears `m_sleepTill` (`reference/ea-StateMachine.cpp:568`), and
// `AIStateMachine::setState` notifies the update, whose `wakeUpNow` sets
// `UPDATE_SLEEP_NONE` (`reference/ea-AIStates.cpp:1050-1059`,
// `reference/ea-AIUpdate.cpp:980-1002`).
//
// `SpecialAbilityUpdate` calls `ai_busy` when unpacking starts. This test
// gives the unit a future state-machine sleep and a future sleepy-heap
// wake, then unpacks; `ai_busy` must clear the sleep and wake the AI.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::special_ability::{PackingState, SpecialAbility};
use oxide_hour_logic::special_power::do_special_power_at_object;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::update::{Phase, UpdateRef};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower TestUnpack
  Enum = SPECIAL_BLACKLOTUS_STEAL_CASH_HACK
  ReloadTime = 0
End
Object TestUnpacker
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = TestUnpack
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = TestUnpack
    StartAbilityRange = 200.0
    UnpackTime = 100
    PackTime = 100
    PreparationTime = 100
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TestTarget
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
";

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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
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

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
    pos: [f32; 3],
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AIUpdateInterface")
}

fn ability_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
        .expect("a SpecialAbilityUpdate")
}

fn ability(list: &ObjectList, object: usize) -> &SpecialAbility {
    let module = ability_module(list, object);
    let ModuleState::SpecialAbility(state) = &list.objects[object].modules[module].state else {
        unreachable!("a SpecialAbilityUpdate")
    };
    state
}

/// `SpecialAbilityUpdate` starts unpacking in `start_pack_animation`, which
/// calls `ai_busy`. That must clear a future state-machine sleep and wake
/// the AI update to the next frame.
#[test]
fn unpacking_clears_the_ai_sleep_and_wakes_the_update() {
    with_game(|list, ctx, human| {
        let unit = spawn(list, ctx, b"TestUnpacker", human, [200.0, 200.0, 0.0]);
        let target = spawn(list, ctx, b"TestTarget", human, [250.0, 200.0, 0.0]);
        do_special_power_at_object(list, ctx, unit, b"TestUnpack", target)
            .expect("the special power is admitted");

        // Sleep both the state machine and the sleepy update well past the
        // unpack start. Only `ai_busy` can wake them.
        let module = ai_module(list, unit);
        if let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state {
            state.machine.as_mut().expect("a machine").sleep_till = ctx.frame + 100;
        }
        let at = UpdateRef {
            object: unit,
            module,
        };
        list.sleepy_updates
            .set_wake_frame(&mut list.objects, at, ctx.frame, 100, Phase::Initial);
        assert_eq!(
            list.objects[unit].modules[module]
                .update
                .expect("an update module")
                .next_call_frame(),
            ctx.frame + 100
        );

        let mut unpacking = false;
        for _ in 0..50 {
            update_objects(list, ctx).unwrap();
            if ability(list, unit).packing == PackingState::Unpacking {
                unpacking = true;
                break;
            }
        }
        assert!(unpacking, "the ability started unpacking");

        let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
            unreachable!("an AI module")
        };
        let machine = state.machine.as_ref().expect("a machine");
        assert_eq!(machine.state, AiStateId::Busy);
        assert_eq!(machine.sleep_till, 0);
        let update = list.objects[unit].modules[module]
            .update
            .expect("an update module");
        // `wakeUpNow` schedules `UPDATE_SLEEP_NONE`; `update_objects` has
        // advanced `ctx.frame` by one, so the next call is this frame.
        assert_eq!(update.next_call_frame(), ctx.frame);
    });
}

/// `privateBusy` clears the machine first (`AIStateMachine::clear`), whose
/// `internalClear` forgets the goal object and position
/// (`reference/ea-StateMachine.cpp:333-338`) and drops the goal path
/// (`reference/ea-AIStates.cpp:1025-1035`). A Saboteur that approached a
/// helicopter and started unpacking under it must not head back for it
/// when a construction later moves it in a temporary `AI_MOVE_TO`, whose
/// `onEnter` prefers the machine's goal object (sw23craft g5, frame 18120).
#[test]
fn unpacking_forgets_the_machines_goal() {
    with_game(|list, ctx, human| {
        let unit = spawn(list, ctx, b"TestUnpacker", human, [200.0, 200.0, 0.0]);
        let target = spawn(list, ctx, b"TestTarget", human, [250.0, 200.0, 0.0]);
        do_special_power_at_object(list, ctx, unit, b"TestUnpack", target)
            .expect("the special power is admitted");
        let module = ai_module(list, unit);
        let target_id = list.objects[target].id;
        if let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state {
            let machine = state.machine.as_mut().expect("a machine");
            machine.goal_object = target_id;
            machine.goal_position = [250.0, 200.0, 0.0];
            machine.goal_path = vec![[250.0, 200.0, 0.0]];
        }

        let mut unpacking = false;
        for _ in 0..50 {
            update_objects(list, ctx).unwrap();
            if ability(list, unit).packing == PackingState::Unpacking {
                unpacking = true;
                break;
            }
        }
        assert!(unpacking, "the ability started unpacking");

        let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
            unreachable!("an AI module")
        };
        let machine = state.machine.as_ref().expect("a machine");
        assert_eq!(machine.state, AiStateId::Busy);
        assert_eq!(machine.goal_object, oxide_hour_logic::object::INVALID_ID);
        assert_eq!(machine.goal_position, [0.0; 3]);
        assert!(machine.goal_path.is_empty());
    });
}
