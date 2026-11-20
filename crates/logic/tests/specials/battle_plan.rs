// `BattlePlanUpdate`'s transition machine, selected through a strategy
// center's real command buttons: an idle building unpacks the plan the
// button's `OPTION_*` names, activates it, and later packs it up before
// unpacking the next. The state machine is driven by `update_objects`, so
// the module's real wake frames and the command dispatch are exercised.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::battle_plan::{BattlePlan, Plan, TransitionStatus};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button;
use iron_dunes_logic::destroy::destroy_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower BattlePlanPower
  ReloadTime = 1000
End
Weapon StrategyCenterGun
  AttackRange = 300.0
  PrimaryDamage = 1.0
End
CommandButton Command_Bombardment
  Command = SPECIAL_POWER
  SpecialPower = BattlePlanPower
  Options = OPTION_ONE
End
CommandButton Command_HoldTheLine
  Command = SPECIAL_POWER
  SpecialPower = BattlePlanPower
  Options = OPTION_TWO
End
CommandButton Command_SearchAndDestroy
  Command = SPECIAL_POWER
  SpecialPower = BattlePlanPower
  Options = OPTION_THREE
End
CommandSet StrategyCenterSet
  1 = Command_Bombardment
  2 = Command_HoldTheLine
  3 = Command_SearchAndDestroy
End
Object StrategyCenter
  KindOf = STRUCTURE IMMOBILE
  CommandSet = StrategyCenterSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = BattlePlanPower
  End
  Behavior = BattlePlanUpdate ModuleTag_Plan
    SpecialPowerTemplate = BattlePlanPower
    BombardmentPlanAnimationTime = 1000
    HoldTheLinePlanAnimationTime = 666
    SearchAndDestroyPlanAnimationTime = 333
    TransitionIdleTime = 233
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object StrategyCenterWithTurret
  KindOf = STRUCTURE IMMOBILE CAN_ATTACK
  CommandSet = StrategyCenterSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = BattlePlanPower
    UpdateModuleStartsAttack = Yes
  End
  Behavior = BattlePlanUpdate ModuleTag_Plan
    SpecialPowerTemplate = BattlePlanPower
    BombardmentPlanAnimationTime = 1000
    HoldTheLinePlanAnimationTime = 666
    SearchAndDestroyPlanAnimationTime = 333
    TransitionIdleTime = 233
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 60
      TurretPitchRate = 60
      AllowsPitch = Yes
      NaturalTurretPitch = 45
      NaturalTurretAngle = -90
      FirePitch = 45
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
    AutoAcquireEnemiesWhenIdle = Yes
  End
  WeaponSet
    Weapon = PRIMARY StrategyCenterGun
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TurretTarget
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10000
    InitialHealth = 10000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object InvalidStrategyCenter
  KindOf = STRUCTURE IMMOBILE
  CommandSet = StrategyCenterSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = BattlePlanPower
  End
  Behavior = BattlePlanUpdate ModuleTag_Plan
    BombardmentPlanAnimationTime = 1000
    HoldTheLinePlanAnimationTime = 666
    SearchAndDestroyPlanAnimationTime = 333
    TransitionIdleTime = 233
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// A game with one human player and no build lists.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    let player = players.local;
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
    f(&mut list, &mut ctx, player);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

fn plan_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::BattlePlan(_)))
        .expect("a BattlePlanUpdate")
}

fn plan_state(list: &ObjectList, object: usize, module: usize) -> BattlePlan {
    match &list.objects[object].modules[module].state {
        ModuleState::BattlePlan(plan) => plan.clone(),
        _ => panic!("a BattlePlanUpdate"),
    }
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn turret_state(
    list: &ObjectList,
    object: usize,
    module: usize,
) -> iron_dunes_logic::module::Turret {
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.turrets[0].clone().expect("a turret"),
        _ => panic!("an AI module"),
    }
}

fn timer_frame(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
            _ => None,
        })
        .expect("a SpecialPowerModule")
}

/// Advance until `frame` is the current frame, running each earlier one.
fn advance_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        update_objects(list, ctx).unwrap();
    }
    assert_eq!(ctx.frame, frame);
}

/// Run the update scheduled at the current frame.
fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

/// Steps until an active Bombardment center starts packing. Retail's
/// `BattlePlanUpdate::update` first idles the center and recenters an
/// off-center turret (the active turret idle-scans), keeping the status
/// active until the turret is in its natural position
/// (`reference/ea-BattlePlanUpdate.cpp:364-392`). Returns the frame of the
/// update that started packing.
fn step_until_bombardment_packs(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    center: usize,
    module: usize,
) -> u32 {
    for _ in 0..600 {
        let frame = ctx.frame;
        step(list, ctx);
        let plan = plan_state(list, center, module);
        if plan.status == TransitionStatus::Packing {
            assert!(!plan.centering_turret);
            return frame;
        }
        assert_eq!(plan.status, TransitionStatus::Active);
        assert!(
            plan.centering_turret,
            "an off-center turret recenters first"
        );
    }
    panic!("the bombardment turret never recentered");
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

#[test]
fn a_battle_plan_unpacks_activates_and_packs_before_the_next_plan() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenterWithTurret", team);
        let module = plan_module(list, center);

        // OPTION_ONE selects Bombardment at once, but the update only runs
        // from the module's real first wake frame.
        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        let plan = plan_state(list, center, module);
        assert_eq!(plan.status, TransitionStatus::Idle);
        assert_eq!(plan.desired_plan, Some(Plan::Bombardment));

        advance_to(list, ctx, 1);
        assert_eq!(
            plan_state(list, center, module).status,
            TransitionStatus::Idle
        );

        // At frame 1, idle with a desired plan unpacks it for its
        // BombardmentPlanAnimationTime.
        step(list, ctx);
        let plan = plan_state(list, center, module);
        assert_eq!(plan.status, TransitionStatus::Unpacking);
        assert_eq!(plan.current_plan, Some(Plan::Bombardment));
        assert_eq!(plan.desired_plan, Some(Plan::Bombardment));
        assert_eq!(plan.next_ready_frame, 1 + 30);

        advance_to(list, ctx, 31);
        assert_eq!(
            plan_state(list, center, module).status,
            TransitionStatus::Unpacking
        );
        step(list, ctx);
        let plan = plan_state(list, center, module);
        assert_eq!(plan.status, TransitionStatus::Active);
        assert_eq!(plan.current_plan, Some(Plan::Bombardment));
        let active_ready = plan.next_ready_frame;
        assert_eq!(active_ready, 31);

        // Selecting the already-active plan changes nothing and does not
        // start a transition.
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        step(list, ctx);
        let plan = plan_state(list, center, module);
        assert_eq!(plan.status, TransitionStatus::Active);
        assert_eq!(plan.current_plan, Some(Plan::Bombardment));
        assert_eq!(plan.desired_plan, Some(Plan::Bombardment));
        assert_eq!(plan.next_ready_frame, active_ready);

        // OPTION_TWO packs the still-current Bombardment for its own
        // animation time, then idles for TransitionIdleTime.
        let hold = button(ctx, b"Command_HoldTheLine");
        do_command_button(list, ctx, center, hold, CommandSource::Script).unwrap();
        let pack_frame = step_until_bombardment_packs(list, ctx, center, module);
        let plan = plan_state(list, center, module);
        assert_eq!(plan.status, TransitionStatus::Packing);
        assert_eq!(plan.current_plan, Some(Plan::Bombardment));
        assert_eq!(plan.desired_plan, Some(Plan::HoldTheLine));
        assert_eq!(plan.next_ready_frame, pack_frame + 30);

        let idle_frame = plan.next_ready_frame;
        advance_to(list, ctx, idle_frame);
        step(list, ctx);
        let plan = plan_state(list, center, module);
        assert_eq!(plan.status, TransitionStatus::Idle);
        assert_eq!(plan.current_plan, None);
        assert_eq!(plan.desired_plan, Some(Plan::HoldTheLine));
        assert_eq!(plan.next_ready_frame, idle_frame + 7);

        let unpack_frame = plan.next_ready_frame;
        advance_to(list, ctx, unpack_frame);
        step(list, ctx);
        let plan = plan_state(list, center, module);
        assert_eq!(plan.status, TransitionStatus::Unpacking);
        assert_eq!(plan.current_plan, Some(Plan::HoldTheLine));
        assert_eq!(plan.desired_plan, Some(Plan::HoldTheLine));
        assert_eq!(plan.next_ready_frame, unpack_frame + 20);
    });
}

#[test]
fn option_three_selects_search_and_destroy() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenter", team);
        let module = plan_module(list, center);
        let search = button(ctx, b"Command_SearchAndDestroy");
        do_command_button(list, ctx, center, search, CommandSource::Script).unwrap();
        assert_eq!(
            plan_state(list, center, module).desired_plan,
            Some(Plan::SearchAndDestroy)
        );
    });
}

#[test]
fn an_invalid_battle_plan_transition_machine_does_nothing() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"InvalidStrategyCenter", team);
        let module = plan_module(list, center);
        let plan = plan_state(list, center, module);
        assert!(plan.invalid_settings);
        assert_eq!(
            (plan.status, plan.next_ready_frame),
            (TransitionStatus::Idle, 0)
        );

        // A press still reaches the object's real SpecialAbility timer,
        // but the BattlePlanUpdate has no power to match, so nothing is
        // selected and the invalid machine never transitions.
        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        advance_to(list, ctx, 1);
        step(list, ctx);
        advance_to(list, ctx, 50);
        let plan = plan_state(list, center, module);
        assert!(plan.invalid_settings);
        assert_eq!(plan.status, TransitionStatus::Idle);
        assert_eq!(plan.current_plan, None);
        assert_eq!(plan.desired_plan, None);
        assert_eq!(plan.next_ready_frame, 0);
    });
}

#[test]
fn destroying_a_strategy_center_with_an_active_or_packing_plan_is_clean() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let active = spawn(list, ctx, b"StrategyCenterWithTurret", team);
        let packing = spawn(list, ctx, b"StrategyCenterWithTurret", team);
        let bombardment = button(ctx, b"Command_Bombardment");
        let hold = button(ctx, b"Command_HoldTheLine");
        do_command_button(list, ctx, active, bombardment, CommandSource::Script).unwrap();
        do_command_button(list, ctx, packing, bombardment, CommandSource::Script).unwrap();

        // Both unpack, then activate at frame 31.
        advance_to(list, ctx, 1);
        step(list, ctx);
        advance_to(list, ctx, 31);
        step(list, ctx);
        assert_eq!(
            plan_state(list, active, plan_module(list, active)).status,
            TransitionStatus::Active
        );

        // Only the second center is told to switch, so it is packing
        // while the first is active.
        do_command_button(list, ctx, packing, hold, CommandSource::Script).unwrap();
        let packing_module = plan_module(list, packing);
        step_until_bombardment_packs(list, ctx, packing, packing_module);
        assert_eq!(
            plan_state(list, packing, packing_module).status,
            TransitionStatus::Packing
        );

        // BattlePlanUpdate::onDelete takes back the active plan's bonus; it
        // has no vision object in 1.04, so neither status stops the
        // destruction.
        destroy_object(list, ctx, active).unwrap();
        destroy_object(list, ctx, packing).unwrap();
        assert_ne!(list.objects[active].status & OBJECT_STATUS_DESTROYED, 0);
        assert_ne!(list.objects[packing].status & OBJECT_STATUS_DESTROYED, 0);
    });
}

#[test]
fn a_bombardment_turret_wakes_and_aims_after_activation() {
    use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
    use iron_dunes_logic::module::TurretState;
    use iron_dunes_logic::object::set_position;
    use iron_dunes_logic::partition;
    use iron_dunes_logic::player::Relationship;

    with_game(|list, ctx, player| {
        ctx.players.players[player]
            .relations
            .insert(0, Relationship::Enemies);
        let own = ctx.players.players[player].default_team.unwrap();
        let theirs = ctx.players.players[0].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenterWithTurret", own);
        let victim = spawn(list, ctx, b"TurretTarget", theirs);
        set_position(list, ctx, center, [100.0, 100.0, 0.0]).unwrap();
        set_position(list, ctx, victim, [200.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        // The attack gives the turret a victim before its first update. The
        // disabled turret then sleeps for 0x3fffffff frames.
        let ai = ai_module(list, center);
        ai_attack_object_with_max_shots(list, ctx, center, ai, victim, 1000, CommandSource::Script)
            .unwrap();
        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();

        advance_to(list, ctx, 1);
        step(list, ctx);
        let turret = turret_state(list, center, ai);
        assert!(!turret.enabled);
        assert!(turret.has_target);
        assert!(turret.sleep_until > ctx.frame);
        let natural = turret.angle;

        // At frame 31 the Bombardment plan activates. `enableTurret` must
        // let the current weapon's turret run now, as `setTurretEnabled`
        // does, instead of leaving its stored sleep in place.
        advance_to(list, ctx, 31);
        step(list, ctx);
        assert_eq!(
            plan_state(list, center, plan_module(list, center)).status,
            TransitionStatus::Active
        );
        let turret = turret_state(list, center, ai);
        assert!(turret.enabled);
        assert_eq!(turret.sleep_until, 31);

        // The next AI update runs the turret's aim state and turns it.
        step(list, ctx);
        let turret = turret_state(list, center, ai);
        assert_ne!(turret.state, TurretState::Idle);
        assert!(
            (turret.angle - natural).abs() > 1e-3,
            "turret stayed at its natural angle {} in state {:?}",
            turret.angle,
            turret.state
        );
    });
}

#[test]
fn a_battle_plan_update_module_starts_attack_does_not_trigger_the_power() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenterWithTurret", team);
        list.scripts = Some(iron_dunes_logic::script_engine::new_map(
            ctx.teams,
            ctx.name_keys,
            ctx.random,
            &[None, None],
        ));
        let ready = timer_frame(list, center);
        assert_eq!(ready, 30);

        // `SpecialPowerModule::doSpecialPower` only calls
        // `triggerSpecialPower` when its update module does not start the
        // attack itself. This strategy center's module does.
        advance_to(list, ctx, 10);
        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        assert_eq!(
            plan_state(list, center, plan_module(list, center)).desired_plan,
            Some(Plan::Bombardment)
        );
        assert!(list
            .scripts
            .as_ref()
            .unwrap()
            .triggered_special_powers
            .is_empty());
        assert_eq!(timer_frame(list, center), ready);

        // The same command on a module that does not start the attack still
        // triggers the power, so the script event itself is wired.
        let plain = spawn(list, ctx, b"StrategyCenter", team);
        do_command_button(list, ctx, plain, bombardment, CommandSource::Script).unwrap();
        assert_eq!(
            list.scripts
                .as_ref()
                .unwrap()
                .triggered_special_powers
                .len(),
            1
        );
    });
}
