// `CommandButtonHuntUpdate::update`'s non-weapon branches: an idle unit with
// a special-power, hijack, carbomb or sabotage button scans its
// `ScanRange` for a victim under the partition's alive, same-map, stealth
// and relationship filters, then orders `doCommandButtonAtObject` from the
// AI. A weapon hunt keeps its temporary lock; any other button sleeps
// forever. `CommandButtonHuntUpdate.cpp` and `PartitionManager.cpp`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{CommandButtonHuntUpdateModuleData, ModuleData};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::hunt::ai_hunt;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::hunt_update;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiStateId, CommandSource, ModuleState, MoveToState, TemporaryState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use iron_dunes_logic::script_engine::{AttackPriorityInfo, ScriptEngine};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::WeaponLock;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::collections::HashMap;

const SCAN_RATE: u32 = 30;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Locomotor Treads
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TREADS
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
SpecialPower HuntPower
End
SpecialPower CaptureBuilding
  Enum = SPECIAL_INFANTRY_CAPTURE_BUILDING
  ReloadTime = 1000
End
ObjectCreationList HuntMarkers
  CreateObject
    ObjectNames = HuntMarker
  End
End
Object HuntMarker
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object EnemyMarker
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object LowMarker
  KindOf = STRUCTURE IMMOBILE
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object HighMarker
  KindOf = STRUCTURE IMMOBILE
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object StealthRider
  KindOf = INFANTRY STEALTH_GARRISON
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
End
Object GarrisonBuilding
  KindOf = STRUCTURE IMMOBILE
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 400
    InitialHealth = 400
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 15
End
Object EnemyOverlord
  KindOf = VEHICLE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = OverlordContain ModuleTag_Contain
    ContainMax = 2
  End
  Locomotor = SET_NORMAL Treads
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
End
CommandButton Command_Hijack
  Command = HIJACK_VEHICLE
End
CommandButton Command_Carbomb
  Command = CONVERT_TO_CARBOMB
End
CommandButton Command_Sabotage
  Command = SABOTAGE_BUILDING
End
CommandButton Command_Power
  Command = SPECIAL_POWER
  SpecialPower = HuntPower
  Options = NEED_TARGET_ENEMY_OBJECT
End
CommandButton Command_Capture
  Command = SPECIAL_POWER
  SpecialPower = CaptureBuilding
  Options = NEED_TARGET_ENEMY_OBJECT
End
CommandButton Command_Fire
  Command = FIRE_WEAPON
  WeaponSlot = PRIMARY
End
CommandButton Command_Switch
  Command = SWITCH_WEAPON
  WeaponSlot = PRIMARY
End
CommandButton Command_Stop
  Command = STOP
End
CommandSet HunterSet
  1 = Command_Hijack
  2 = Command_Carbomb
  3 = Command_Sabotage
  4 = Command_Power
  5 = Command_Fire
  6 = Command_Switch
  7 = Command_Stop
  8 = Command_Capture
End
Object Hunter
  KindOf = INFANTRY
  CommandSet = HunterSet
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = CommandButtonHuntUpdate ModuleTag_Hunt
    ; `parseDurationUnsignedInt`: 1000 msec is 30 frames.
    ScanRate = 1000
    ScanRange = 200
  End
  Behavior = ConvertToHijackedVehicleCrateCollide ModuleTag_Hijack
  End
  Behavior = ConvertToCarBombCrateCollide ModuleTag_Carbomb
  End
  Behavior = SabotageCommandCenterCrateCollide ModuleTag_Sabotage
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = HuntPower
    OCL = HuntMarkers
    CreateLocation = CREATE_AT_LOCATION
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
End
Object AbilityHunter
  KindOf = INFANTRY
  CommandSet = HunterSet
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = CommandButtonHuntUpdate ModuleTag_Hunt
    ScanRate = 1000
    ScanRange = 200
  End
  Behavior = SpecialAbility ModuleTag_Timer
    SpecialPowerTemplate = CaptureBuilding
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = CaptureBuilding
    StartAbilityRange = 200
    PreparationTime = 150
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
End
Object EnemyVehicle
  KindOf = VEHICLE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Treads
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
End
Object EnemyInfantry
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
End
Object CarbombVehicle
  KindOf = VEHICLE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Treads
  WeaponSet
    Conditions = CARBOMB
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
End
Object EnemyCommandCenter
  KindOf = STRUCTURE COMMANDCENTER IMMOBILE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 400
    InitialHealth = 400
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 15
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    // The retail GameData.ini sets this; the constructor's zero would divide
    // by zero in the priority scan.
    data.ai_data.attack_priority_distance_modifier = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human, enemies) in [
        ("Neutral", false, ""),
        ("Human", true, "Computer"),
        ("Computer", false, "Human"),
    ] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerEnemies", DictValue::AsciiString(enemies.into()));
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
    let computer = players
        .players
        .iter()
        .position(|p| p.name == b"Computer")
        .expect("a computer player");
    let neutral = players
        .players
        .iter()
        .position(|p| p.name == b"Neutral")
        .expect("a neutral player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    data.global_data.partition_cell_size = 40.0;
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
    f(&mut list, &mut ctx, human, computer, neutral);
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

fn hunt_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::CommandButtonHunt { .. }))
        .expect("a CommandButtonHuntUpdate")
}

fn hunt_data<'a>(
    list: &ObjectList,
    ctx: &'a NewObjectContext<'_>,
    object: usize,
) -> &'a CommandButtonHuntUpdateModuleData {
    let thing = &ctx.things.templates[list.objects[object].template];
    thing
        .behavior_modules
        .iter()
        .find_map(|m| match &ctx.things.module_data[m.data].data {
            ModuleData::CommandButtonHuntUpdate(d) => Some(d),
            _ => None,
        })
        .expect("a CommandButtonHuntUpdate")
}

fn set_hunt(list: &mut ObjectList, object: usize, button: usize) {
    let module = hunt_module(list, object);
    list.objects[object].modules[module].state = ModuleState::CommandButtonHunt {
        button: Some(button),
    };
}

/// A freshly created pre-built object starts its special power recharging
/// (`SpecialPowerModule::SpecialPowerModule`), so the hunt's
/// `ActionManager::canDoSpecialPowerAtObject` readiness gate rejects it until
/// the timer expires. Tests that want the ability to start make it ready.
fn make_power_ready(list: &mut ObjectList, object: usize, power: &[u8]) {
    for module in &mut list.objects[object].modules {
        if let ModuleState::SpecialPower(timer) = &mut module.state {
            if timer.power == power {
                timer.available_on_frame = 0;
            }
        }
    }
}

fn ai_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    state
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

fn hunt_once(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) -> u32 {
    let module = hunt_module(list, object);
    let data = hunt_data(list, ctx, object).clone();
    hunt_update(list, ctx, object, module, &data).unwrap()
}

fn created_hunt_markers(list: &ObjectList, ctx: &NewObjectContext<'_>) -> Vec<(usize, [f32; 3])> {
    let marker = template(ctx, b"HuntMarker");
    list.objects
        .iter()
        .enumerate()
        .filter(|(_, o)| o.template == marker)
        .map(|(index, o)| (index, o.position))
        .collect()
}

#[test]
fn a_hijack_hunt_enters_the_nearest_accepted_vehicle_within_range() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"Hunter", human_team, [100.0, 100.0, 0.0]);
        // `DISABLED_UNMANNED` (bit 5), as a sniped vehicle is left.
        let vehicle = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        list.objects[vehicle].disabled_mask |= 1 << 5;
        list.objects[vehicle].disabled_till_frame[5] = 0x3fff_ffff;
        // Closer, but not a vehicle, so `canHijackVehicle` rejects it.
        let decoy = spawn(
            list,
            ctx,
            b"EnemyInfantry",
            computer_team,
            [120.0, 100.0, 0.0],
        );
        // A valid vehicle beyond `ScanRange`.
        let far = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [350.0, 100.0, 0.0],
        );
        list.objects[far].disabled_mask |= 1 << 5;
        partition::update(list, ctx).unwrap();
        // `isObjectShroudedForAction`: a human's hunt passes over fogged
        // targets, so the human sees the whole map here.
        list.partition.reveal_map_for_player_permanently(human);

        let hijack = button(ctx, b"Command_Hijack");
        set_hunt(list, hunter, hijack);
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);

        let expected = list.objects[vehicle].id;
        assert!(matches!(
            &ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Enter(state) if state.goal == expected
        ));
        assert_eq!(
            ai_state(list, hunter).last_command_source,
            CommandSource::Ai
        );
        assert_ne!(list.objects[vehicle].id, list.objects[far].id);
        assert_ne!(list.objects[decoy].id, expected);
    });
}

/// `ActionManager::canHijackVehicle` asks `isObjectShroudedForAction` with
/// the hunt's `CMD_FROM_AI` (`Common/RTS/ActionManager.cpp:868` in the EA
/// checkout), so a human's hunt scans past a fogged vehicle to the next one
/// it can see, rather than picking it and then failing to enter it.
#[test]
fn a_human_hijack_hunt_passes_over_a_fogged_vehicle() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"Hunter", human_team, [100.0, 100.0, 0.0]);
        let fogged = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        let seen = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [250.0, 100.0, 0.0],
        );
        for vehicle in [fogged, seen] {
            list.objects[vehicle].disabled_mask |= 1 << 5;
            list.objects[vehicle].disabled_till_frame[5] = 0x3fff_ffff;
        }
        partition::update(list, ctx).unwrap();
        list.partition.reveal_map_for_player_permanently(human);
        let cells = list.partition.data[fogged]
            .as_ref()
            .expect("a partitioned vehicle")
            .cells
            .clone();
        assert!(!cells.is_empty(), "the vehicle is on the map");
        for cell in cells {
            list.partition.cells[cell].shroud[human].current = 0;
        }

        set_hunt(list, hunter, button(ctx, b"Command_Hijack"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);

        let expected = list.objects[seen].id;
        assert!(matches!(
            &ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Enter(state) if state.goal == expected
        ));
    });
}

#[test]
fn a_hijack_hunt_does_not_select_a_target_beyond_scan_range() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"Hunter", human_team, [100.0, 100.0, 0.0]);
        let far = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [350.0, 100.0, 0.0],
        );
        list.objects[far].disabled_mask |= 1 << 5;
        partition::update(list, ctx).unwrap();

        set_hunt(list, hunter, button(ctx, b"Command_Hijack"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);
        assert!(matches!(
            ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Idle
        ));
    });
}

fn ability_state(
    list: &ObjectList,
    object: usize,
) -> &iron_dunes_logic::special_ability::SpecialAbility {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
        .expect("a SpecialAbilityUpdate");
    let ModuleState::SpecialAbility(state) = &list.objects[object].modules[module].state else {
        unreachable!("a SpecialAbilityUpdate");
    };
    state
}

/// The special power branch waits for a `SpecialAbilityUpdate`; one that is
/// not an ability at all (an OCL special power) is never hunted, as in
/// `findSpecialAbilityUpdate` returning null.
#[test]
fn an_ocl_only_special_power_hunt_sleeps_forever() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"Hunter", human_team, [100.0, 100.0, 0.0]);
        spawn(
            list,
            ctx,
            b"EnemyMarker",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        let before = list.objects.len();
        set_hunt(list, hunter, button(ctx, b"Command_Power"));
        assert_eq!(
            hunt_once(list, ctx, hunter),
            iron_dunes_logic::update::UPDATE_SLEEP_FOREVER
        );
        assert_eq!(list.objects.len(), before);
        assert!(created_hunt_markers(list, ctx).is_empty());
        assert!(matches!(
            ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Idle
        ));
    });
}

#[test]
fn a_special_power_hunt_targets_the_best_visible_enemy_with_its_ability() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"AbilityHunter", human_team, [100.0, 100.0, 0.0]);
        make_power_ready(list, hunter, b"CaptureBuilding");
        // The nearest object is friendly; the filter rejects it before the
        // attack-priority scan. The stealthed enemy is nearer than the
        // visible one but undetected, so it is skipped too.
        let friendly = spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            human_team,
            [120.0, 100.0, 0.0],
        );
        let stealthed = spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [140.0, 100.0, 0.0],
        );
        list.objects[stealthed].status |= 1 << 16;
        // Off the map, so `PartitionFilterSameMapStatus` rejects it.
        let off_map = spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        list.objects[off_map].off_map = true;
        let enemy = spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [180.0, 100.0, 0.0],
        );
        let far = spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [350.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        // `isObjectShroudedForAction`: a human's hunt passes over fogged
        // targets, so the human sees the whole map here.
        list.partition.reveal_map_for_player_permanently(human);

        set_hunt(list, hunter, button(ctx, b"Command_Capture"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);

        let ability = ability_state(list, hunter);
        assert_eq!(ability.target, list.objects[enemy].id);
        assert!(ability.active);
        assert_eq!(
            ai_state(list, hunter).last_command_source,
            CommandSource::Ai
        );
        assert_ne!(ability.target, list.objects[friendly].id);
        assert_ne!(ability.target, list.objects[stealthed].id);
        assert_ne!(ability.target, list.objects[off_map].id);
        assert_ne!(ability.target, list.objects[far].id);
    });
}

/// `AIUpdateInterface::isIdle` reads the machine's current state only
/// (`reference/community-AIUpdate.cpp:3124-3132`): a temporary move out of
/// the way running over the idle state leaves the unit idle, so the hunt
/// still scans and uses its power. In 00-31-22 at frame 9883 a Red Guard,
/// told to hunt while it moved out of the way, used its capture ability.
#[test]
fn a_special_power_hunt_runs_over_a_temporary_move_out_of_the_way() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"AbilityHunter", human_team, [100.0, 100.0, 0.0]);
        make_power_ready(list, hunter, b"CaptureBuilding");
        let enemy = spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [180.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        list.partition.reveal_map_for_player_permanently(human);

        let module = list.objects[hunter]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(state) = &mut list.objects[hunter].modules[module].state else {
            unreachable!("an AI module");
        };
        let machine = state.machine.as_mut().unwrap();
        assert!(matches!(machine.state, AiStateId::Idle));
        machine.temporary = Some(TemporaryState {
            move_to: MoveToState {
                goal_position: [120.0, 100.0, 0.0],
                path_goal_position: [120.0, 100.0, 0.0],
                blocked_repath_timestamp: 0,
                adjusts_destination: false,
                waiting_for_path: false,
                try_one_more_repath: false,
                path_timestamp: 0,
            },
            frame_end: 1000,
            is_move_to: false,
            busy: false,
            running: false,
            follow: None,
        });

        set_hunt(list, hunter, button(ctx, b"Command_Capture"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);
        let ability = ability_state(list, hunter);
        assert_eq!(ability.target, list.objects[enemy].id);
        assert!(ability.active);
    });
}

#[test]
fn a_special_power_hunt_with_no_target_only_sleeps() {
    with_game(|list, ctx, human, _computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let hunter = spawn(list, ctx, b"AbilityHunter", human_team, [300.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();

        let before = list.objects.len();
        set_hunt(list, hunter, button(ctx, b"Command_Capture"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);
        assert_eq!(list.objects.len(), before);
        assert_eq!(ability_state(list, hunter).target, INVALID_ID);
        assert!(matches!(
            ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Idle
        ));
    });
}

#[test]
fn a_special_power_hunt_waits_for_an_unready_power() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"AbilityHunter", human_team, [100.0, 100.0, 0.0]);
        spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        // A newly created pre-built object is still recharging, so
        // `ActionManager::canDoSpecialPowerAtObject` rejects the candidate.
        // Nothing starts and the hunt takes no idle-offset draw.
        set_hunt(list, hunter, button(ctx, b"Command_Capture"));
        let before = ctx.random.state();
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);
        assert_eq!(ctx.random.state(), before);
        assert_eq!(ability_state(list, hunter).target, INVALID_ID);
        assert!(matches!(
            ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Idle
        ));
    });
}

#[test]
fn a_team_hunt_button_on_an_unready_power_only_idles_once() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"AbilityHunter", human_team, [100.0, 100.0, 0.0]);
        spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        // `CommandButtonHuntUpdate::setCommandButton` calls `aiIdle` once,
        // then its immediate update scans. The recharging ability is rejected,
        // so neither `initiateIntent` nor `startFacing` calls `aiIdle` again.
        let mut once = Random::from_state(ctx.random.state());
        once.inclusive_i32(0, 60);
        iron_dunes_logic::command_button::team_hunt_with_command_button(
            list,
            ctx,
            human_team,
            button(ctx, b"Command_Capture"),
        )
        .unwrap();

        assert_eq!(ctx.random.state(), once.state());
        assert_eq!(ability_state(list, hunter).target, INVALID_ID);
        assert!(matches!(
            ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Idle
        ));
    });
}

#[test]
fn a_carbomb_hunt_allows_neutrals_and_a_sabotage_hunt_enters_an_enemy_building() {
    with_game(|list, ctx, human, computer, neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let neutral_team = ctx.players.players[neutral].default_team.unwrap();
        let carbomber = spawn(list, ctx, b"Hunter", human_team, [100.0, 200.0, 0.0]);
        let target = spawn(
            list,
            ctx,
            b"CarbombVehicle",
            neutral_team,
            [150.0, 200.0, 0.0],
        );
        let saboteur = spawn(list, ctx, b"Hunter", human_team, [100.0, 300.0, 0.0]);
        let command_center = spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [150.0, 300.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        // `isObjectShroudedForAction`: a human's hunt passes over fogged
        // targets, so the human sees the whole map here.
        list.partition.reveal_map_for_player_permanently(human);

        set_hunt(list, carbomber, button(ctx, b"Command_Carbomb"));
        assert_eq!(hunt_once(list, ctx, carbomber), SCAN_RATE);
        let target_id = list.objects[target].id;
        assert!(matches!(
            &ai_state(list, carbomber).machine.as_ref().unwrap().state,
            AiStateId::Enter(state) if state.goal == target_id
        ));
        assert_eq!(
            ai_state(list, carbomber).last_command_source,
            CommandSource::Ai
        );

        set_hunt(list, saboteur, button(ctx, b"Command_Sabotage"));
        assert_eq!(hunt_once(list, ctx, saboteur), SCAN_RATE);
        let center_id = list.objects[command_center].id;
        assert!(matches!(
            &ai_state(list, saboteur).machine.as_ref().unwrap().state,
            AiStateId::Enter(state) if state.goal == center_id
        ));
        assert_eq!(
            ai_state(list, saboteur).last_command_source,
            CommandSource::Ai
        );
    });
}

#[test]
fn a_special_power_hunt_waits_while_its_ability_is_active() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"AbilityHunter", human_team, [100.0, 100.0, 0.0]);
        spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        let module = list.objects[hunter]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
            .expect("a SpecialAbilityUpdate");
        let ModuleState::SpecialAbility(state) = &mut list.objects[hunter].modules[module].state
        else {
            unreachable!("a SpecialAbilityUpdate");
        };
        state.active = true;

        set_hunt(list, hunter, button(ctx, b"Command_Capture"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);
        assert_eq!(ability_state(list, hunter).target, INVALID_ID);
        assert!(matches!(
            ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Idle
        ));
    });
}

#[test]
fn a_special_power_hunt_prefers_a_priority_target_over_a_nearer_one() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let low = template(ctx, b"LowMarker");
        let high = template(ctx, b"HighMarker");
        let empty = AttackPriorityInfo {
            name: Vec::new(),
            default_priority: 1,
            priorities: HashMap::new(),
        };
        let mut priorities = HashMap::new();
        priorities.insert(low, 1);
        priorities.insert(high, 10);
        let mut scripts = ScriptEngine::default();
        scripts.attack_infos = vec![
            empty,
            AttackPriorityInfo {
                name: b"PRIORITY".to_vec(),
                default_priority: 1,
                priorities,
            },
        ];
        list.scripts = Some(Box::new(scripts));
        let hunter = spawn(list, ctx, b"AbilityHunter", human_team, [100.0, 100.0, 0.0]);
        make_power_ready(list, hunter, b"CaptureBuilding");
        let ai = list.objects[hunter]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(state) = &mut list.objects[hunter].modules[ai].state else {
            unreachable!("an AI module");
        };
        state.attack_info = Some(1);
        // The low-priority target is nearer; the high-priority one wins.
        spawn(list, ctx, b"LowMarker", computer_team, [140.0, 100.0, 0.0]);
        let nearest = spawn(list, ctx, b"LowMarker", computer_team, [130.0, 100.0, 0.0]);
        let priority = spawn(list, ctx, b"HighMarker", computer_team, [180.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        // `isObjectShroudedForAction`: a human's hunt passes over fogged
        // targets, so the human sees the whole map here.
        list.partition.reveal_map_for_player_permanently(human);

        set_hunt(list, hunter, button(ctx, b"Command_Capture"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);
        let ability = ability_state(list, hunter);
        assert_eq!(ability.target, list.objects[priority].id);
        assert_ne!(ability.target, list.objects[nearest].id);
    });
}

/// `AI::findClosestEnemy` raises a target's priority to its riders' only
/// through `getContain()`, which is null for an object with no contain
/// module (ea-AI.cpp:694): nothing pointed at it counts as its rider, and
/// the port does not walk the object list looking for some. An AI hunt
/// with an attack priority set takes the far high-priority enemy over the
/// near low one, even with a stray high-priority object naming the near one
/// as its container.
#[test]
fn a_priority_hunt_finds_no_riders_in_an_object_that_cannot_contain() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let low = template(ctx, b"AbilityHunter");
        let high = template(ctx, b"Hunter");
        let empty = AttackPriorityInfo {
            name: Vec::new(),
            default_priority: 1,
            priorities: HashMap::new(),
        };
        let mut priorities = HashMap::new();
        priorities.insert(low, 1);
        priorities.insert(high, 10);
        let mut scripts = ScriptEngine::default();
        scripts.attack_infos = vec![
            empty,
            AttackPriorityInfo {
                name: b"PRIORITY".to_vec(),
                default_priority: 1,
                priorities,
            },
        ];
        list.scripts = Some(Box::new(scripts));
        let hunter = spawn(list, ctx, b"Hunter", human_team, [100.0, 100.0, 0.0]);
        let nearest = spawn(
            list,
            ctx,
            b"AbilityHunter",
            computer_team,
            [130.0, 100.0, 0.0],
        );
        let priority = spawn(list, ctx, b"Hunter", computer_team, [180.0, 100.0, 0.0]);
        // A high-priority object far out of range that names the nearer
        // enemy as its container, which that enemy cannot be.
        let stray = spawn(list, ctx, b"Hunter", computer_team, [4000.0, 4000.0, 0.0]);
        list.set_contained_by(stray, Some(nearest));
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let ai = list.objects[hunter]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(state) = &mut list.objects[hunter].modules[ai].state else {
            unreachable!("an AI module");
        };
        state.attack_info = Some(1);
        ai_hunt(list, ctx, hunter, ai, CommandSource::Script).unwrap();
        let hunt_goal = |list: &ObjectList| match &ai_state(list, hunter)
            .machine
            .as_ref()
            .expect("a machine")
            .state
        {
            AiStateId::Hunt(hunt) => hunt.goal,
            other => panic!("not hunting: {other:?}"),
        };
        // The hunt's first scan comes within its scan rate.
        for _ in 0..SCAN_RATE {
            if hunt_goal(list) != INVALID_ID {
                break;
            }
            ctx.frame += 1;
            iron_dunes_logic::frame::update_sleepy_modules(list, ctx).unwrap();
        }
        assert_eq!(hunt_goal(list), list.objects[priority].id);
        assert_ne!(hunt_goal(list), list.objects[nearest].id);
    });
}

#[test]
fn weapon_and_stop_hunts_keep_their_existing_results() {
    with_game(|list, ctx, human, _computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let hunter = spawn(list, ctx, b"Hunter", human_team, [300.0, 50.0, 0.0]);
        partition::update(list, ctx).unwrap();

        set_hunt(list, hunter, button(ctx, b"Command_Fire"));
        assert_eq!(
            hunt_once(list, ctx, hunter),
            iron_dunes_logic::update::UPDATE_SLEEP_NONE
        );
        assert_eq!(
            list.objects[hunter].weapon_set.lock,
            WeaponLock::Temporarily
        );

        set_hunt(list, hunter, button(ctx, b"Command_Switch"));
        assert_eq!(
            hunt_once(list, ctx, hunter),
            iron_dunes_logic::update::UPDATE_SLEEP_NONE
        );
        assert_eq!(
            list.objects[hunter].weapon_set.lock,
            WeaponLock::Temporarily
        );

        set_hunt(list, hunter, button(ctx, b"Command_Stop"));
        assert_eq!(
            hunt_once(list, ctx, hunter),
            iron_dunes_logic::update::UPDATE_SLEEP_FOREVER
        );
    });
}

#[test]
fn the_four_non_weapon_hunts_never_report_unsupported() {
    with_game(|list, ctx, human, computer, neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let neutral_team = ctx.players.players[neutral].default_team.unwrap();
        let hijacker = spawn(list, ctx, b"Hunter", human_team, [100.0, 100.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        list.objects[vehicle].disabled_mask |= 1 << 5;
        let carbomber = spawn(list, ctx, b"Hunter", human_team, [100.0, 200.0, 0.0]);
        spawn(
            list,
            ctx,
            b"CarbombVehicle",
            neutral_team,
            [150.0, 200.0, 0.0],
        );
        let saboteur = spawn(list, ctx, b"Hunter", human_team, [100.0, 300.0, 0.0]);
        spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [150.0, 300.0, 0.0],
        );
        let power = spawn(list, ctx, b"AbilityHunter", human_team, [300.0, 300.0, 0.0]);
        spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [350.0, 300.0, 0.0],
        );
        partition::update(list, ctx).unwrap();

        for (unit, name) in [
            (hijacker, b"Command_Hijack".as_slice()),
            (carbomber, b"Command_Carbomb".as_slice()),
            (saboteur, b"Command_Sabotage".as_slice()),
            (power, b"Command_Capture".as_slice()),
        ] {
            set_hunt(list, unit, button(ctx, name));
            assert_eq!(hunt_once(list, ctx, unit), SCAN_RATE);
        }
    });
}

/// `PartitionFilterStealthedAndUndetected` hides a container through its
/// *apparent* controlling player. An `OpenContain` (an overlord, transport,
/// cave or parachute) reports none, so its hidden riders do not hide it.
#[test]
fn an_enemy_overlord_full_of_undetected_stealth_riders_is_still_hijackable() {
    with_game(|list, ctx, human, computer, _neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hunter = spawn(list, ctx, b"Hunter", human_team, [100.0, 100.0, 0.0]);
        let overlord = spawn(
            list,
            ctx,
            b"EnemyOverlord",
            computer_team,
            [150.0, 100.0, 0.0],
        );
        // A farther vehicle would be the pick if the overlord were wrongly
        // hidden by its riders.
        let farther = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [250.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"StealthRider", computer_team, [0.0, 0.0, 0.0]);
        list.objects[rider].status |= 1 << 16;
        let module = list.objects[overlord]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Overlord(_)))
            .expect("an OverlordContain");
        let ModuleState::Overlord(contain) = &mut list.objects[overlord].modules[module].state
        else {
            unreachable!("an OverlordContain");
        };
        contain.contained.push(rider);
        contain.stealth_units_contained = 1;
        list.set_contained_by(rider, Some(overlord));
        partition::update(list, ctx).unwrap();
        // `isObjectShroudedForAction`: a human's hunt passes over fogged
        // targets, so the human sees the whole map here.
        list.partition.reveal_map_for_player_permanently(human);

        set_hunt(list, hunter, button(ctx, b"Command_Hijack"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);
        let expected = list.objects[overlord].id;
        assert!(matches!(
            &ai_state(list, hunter).machine.as_ref().unwrap().state,
            AiStateId::Enter(state) if state.goal == expected
        ));
        assert_ne!(list.objects[farther].id, expected);
    });
}

/// A garrison hides its controller from a non-allied observer when every
/// rider is stealthed and the first is undetected, so it is skipped even
/// though the hunt is a building capture (which ignores the relationship
/// filter).
#[test]
fn a_hidden_stealth_garrison_is_not_a_capture_target() {
    with_game(|list, ctx, human, computer, neutral| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let neutral_team = ctx.players.players[neutral].default_team.unwrap();
        // The garrison appears to be its pre-garrison neutral team, which
        // the hunter's team is at war with.
        ctx.players.players[human]
            .relations
            .insert(neutral, Relationship::Enemies);
        ctx.players.players[neutral]
            .relations
            .insert(human, Relationship::Enemies);
        let hunter = spawn(list, ctx, b"AbilityHunter", human_team, [100.0, 100.0, 0.0]);
        make_power_ready(list, hunter, b"CaptureBuilding");
        let garrison = spawn(
            list,
            ctx,
            b"GarrisonBuilding",
            neutral_team,
            [150.0, 100.0, 0.0],
        );
        // The farther building is the only visible capture target.
        let farther = spawn(
            list,
            ctx,
            b"EnemyCommandCenter",
            computer_team,
            [250.0, 100.0, 0.0],
        );
        let rider = spawn(list, ctx, b"StealthRider", computer_team, [0.0, 0.0, 0.0]);
        list.objects[rider].status |= 1 << 16;
        let module = list.objects[garrison]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .expect("a GarrisonContain");
        let ModuleState::Garrison(state) = &mut list.objects[garrison].modules[module].state else {
            unreachable!("a GarrisonContain");
        };
        state.original_team = Some(neutral_team);
        state.contain.contained.push(rider);
        state.contain.stealth_units_contained = 1;
        // `recalcApparentControllingPlayer` joins the first rider's team.
        list.objects[garrison].team = computer_team;
        list.set_contained_by(rider, Some(garrison));
        partition::update(list, ctx).unwrap();
        // `isObjectShroudedForAction`: a human's hunt passes over fogged
        // targets, so the human sees the whole map here.
        list.partition.reveal_map_for_player_permanently(human);

        set_hunt(list, hunter, button(ctx, b"Command_Capture"));
        assert_eq!(hunt_once(list, ctx, hunter), SCAN_RATE);
        assert_eq!(ability_state(list, hunter).target, list.objects[farther].id);
    });
}

/// `AIUpdateInterface::aiDoCommand` asks `isAllowedToRespondToAiCommands`
/// before `privateHunt`: a computer player's unit asleep ignores a hunt (the
/// ShockWave Training01 GLA patrol's TEAM_HUNT at frame 894), while an awake
/// one and a human player's sleeping unit hunt.
#[test]
fn a_sleeping_computer_unit_ignores_a_hunt() {
    with_game(|list, ctx, human, computer, _neutral| {
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let human_team = ctx.players.players[human].default_team.unwrap();
        let asleep = spawn(list, ctx, b"Hunter", computer_team, [300.0, 300.0, 0.0]);
        let awake = spawn(list, ctx, b"Hunter", computer_team, [400.0, 300.0, 0.0]);
        let human_asleep = spawn(list, ctx, b"Hunter", human_team, [500.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let ai_module = |list: &ObjectList, object: usize| {
            list.objects[object]
                .modules
                .iter()
                .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
                .expect("an AI module")
        };
        for object in [asleep, human_asleep] {
            let module = ai_module(list, object);
            let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
                unreachable!("an AI module");
            };
            state.attitude = -2; // `AI_SLEEP`.
        }
        let hunting = |list: &ObjectList, object: usize| {
            matches!(
                ai_state(list, object).machine.as_ref().map(|m| &m.state),
                Some(AiStateId::Hunt(_))
            )
        };
        for object in [asleep, awake, human_asleep] {
            let module = ai_module(list, object);
            ai_hunt(list, ctx, object, module, CommandSource::Script).unwrap();
        }
        assert!(!hunting(list, asleep));
        assert_eq!(
            ai_state(list, asleep).last_command_source,
            CommandSource::Ai
        );
        assert!(hunting(list, awake));
        assert!(hunting(list, human_asleep));
    });
}

type Order = fn(&mut ObjectList, &mut NewObjectContext<'_>, usize, usize) -> std::io::Result<()>;

#[test]
fn a_sleeping_computer_unit_ignores_a_guard_and_a_position_attack() {
    with_game(|list, ctx, _human, computer, _neutral| {
        let team = ctx.players.players[computer].default_team.unwrap();
        let asleep = spawn(list, ctx, b"Hunter", team, [300.0, 300.0, 0.0]);
        let awake = spawn(list, ctx, b"Hunter", team, [400.0, 300.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let ai_module = |list: &ObjectList, object: usize| {
            list.objects[object]
                .modules
                .iter()
                .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
                .expect("an AI module")
        };
        let module = ai_module(list, asleep);
        let ModuleState::Ai(state) = &mut list.objects[asleep].modules[module].state else {
            unreachable!("an AI module");
        };
        state.attitude = -2; // `AI_SLEEP`.
        let machine = |list: &ObjectList, object: usize| {
            format!(
                "{:?}",
                ai_state(list, object).machine.as_ref().map(|m| &m.state)
            )
        };
        // `aiGuard` and `aiAttackPosition` go through `aiDoCommand`, whose
        // `isAllowedToRespondToAiCommands` refuses a computer player's
        // sleeping unit.
        let orders: [Order; 2] = [
            |list, ctx, object, module| {
                iron_dunes_logic::ai::guard::ai_guard(
                    list,
                    ctx,
                    object,
                    module,
                    iron_dunes_logic::module::GuardTarget::Position([350.0, 600.0, 0.0]),
                    iron_dunes_logic::module::GuardMode::Normal,
                    CommandSource::Script,
                )
            },
            |list, ctx, object, module| {
                iron_dunes_logic::ai::chase::ai_attack_position(
                    list,
                    ctx,
                    object,
                    module,
                    [350.0, 600.0, 0.0],
                    -1,
                    CommandSource::Script,
                )
            },
        ];
        for order in orders {
            let asleep_before = machine(list, asleep);
            let awake_before = machine(list, awake);
            for object in [asleep, awake] {
                let module = ai_module(list, object);
                order(list, ctx, object, module).unwrap();
            }
            assert_eq!(machine(list, asleep), asleep_before);
            assert_eq!(
                ai_state(list, asleep).last_command_source,
                CommandSource::Ai
            );
            assert_ne!(machine(list, awake), awake_before);
        }
    });
}

#[test]
fn a_sleeping_computer_unit_ignores_an_object_attack_and_a_tunnel_guard() {
    with_game(|list, ctx, human, computer, _neutral| {
        let team = ctx.players.players[computer].default_team.unwrap();
        let enemy_team = ctx.players.players[human].default_team.unwrap();
        let asleep = spawn(list, ctx, b"Hunter", team, [300.0, 300.0, 0.0]);
        let awake = spawn(list, ctx, b"Hunter", team, [400.0, 300.0, 0.0]);
        let victim = spawn(list, ctx, b"Hunter", enemy_team, [350.0, 500.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let ai_module = |list: &ObjectList, object: usize| {
            list.objects[object]
                .modules
                .iter()
                .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
                .expect("an AI module")
        };
        let module = ai_module(list, asleep);
        let ModuleState::Ai(state) = &mut list.objects[asleep].modules[module].state else {
            unreachable!("an AI module");
        };
        state.attitude = -2; // `AI_SLEEP`.
        let machine = |list: &ObjectList, object: usize| {
            format!(
                "{:?}",
                ai_state(list, object).machine.as_ref().map(|m| &m.state)
            )
        };
        // `aiAttackObject` (with or without a shot limit, forced or not) and
        // `aiGuardTunnelNetwork` go through `aiDoCommand`, whose
        // `isAllowedToRespondToAiCommands` refuses a computer player's
        // sleeping unit (`ea-AIUpdate.cpp:2596-2629`).
        assert_eq!(victim, list.objects.len() - 1);
        let orders: [Order; 4] = [
            |list, ctx, object, module| {
                let victim = list.objects.len() - 1;
                iron_dunes_logic::ai::attack::ai_attack_object(list, ctx, object, module, victim)
            },
            |list, ctx, object, module| {
                let victim = list.objects.len() - 1;
                iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots(
                    list,
                    ctx,
                    object,
                    module,
                    victim,
                    2,
                    CommandSource::Script,
                )
            },
            |list, ctx, object, module| {
                let victim = list.objects.len() - 1;
                iron_dunes_logic::ai::attack::ai_force_attack_object_with_max_shots(
                    list,
                    ctx,
                    object,
                    module,
                    victim,
                    2,
                    CommandSource::Script,
                )
            },
            |list, ctx, object, module| {
                iron_dunes_logic::ai::tunnel_guard::ai_guard_tunnel_network(
                    list,
                    ctx,
                    object,
                    module,
                    iron_dunes_logic::module::GuardMode::Normal,
                    CommandSource::Script,
                )
            },
        ];
        for (i, order) in orders.into_iter().enumerate() {
            let asleep_before = machine(list, asleep);
            let awake_before = machine(list, awake);
            for object in [asleep, awake] {
                let module = ai_module(list, object);
                order(list, ctx, object, module).unwrap();
            }
            assert_eq!(machine(list, asleep), asleep_before, "order {i}");
            assert_eq!(
                ai_state(list, asleep).last_command_source,
                CommandSource::Ai
            );
            if i == 0 {
                assert_ne!(machine(list, awake), awake_before);
            }
        }
    });
}
