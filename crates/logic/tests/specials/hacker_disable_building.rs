// `SPECIAL_HACKER_DISABLE_BUILDING` and the shared
// `SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK`: the preparation's data stream,
// the `DISABLED_HACKED` timer set at the trigger, its repeated persistent
// trigger, the abort paths and the stock effect durations, through the real
// `SpecialAbilityUpdate` lifecycle.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::{ModuleData, MODEL_CONDITION_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_ability::{PackingState, SpecialAbility};
use oxide_hour_logic::special_power::do_special_power_at_object;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `DISABLED_HACKED`, the second `DisabledType`.
const DISABLED_HACKED: usize = 1;

/// The stock Hacker's `SpecialAbilityHackerDisableBuilding` shape:
/// `StartAbilityRange` 150, `UnpackTime` 7300 ms, `PackTime` 5133 ms,
/// `PreparationTime` 3000 ms, `PersistentPrepTime` 333 ms, `EffectDuration`
/// 2000 ms and `SpecialObject` `BinaryDataStream`
/// (`target/ini_dump/Data_INI_Object_chinainfantry.ini:1344-1361`).
///
/// The stock Black Lotus vehicle disable is `UnpackTime` 2000 ms, `PackTime`
/// 1000 ms, `PreparationTime` 2000 ms, `EffectDuration` 15000 ms and the same
/// data stream (`target/ini_dump/Data_INI_Object_chinainfantry.ini:732-746`).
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
SpecialPower HackerDisable
  Enum = SPECIAL_HACKER_DISABLE_BUILDING
  ReloadTime = 500
End
SpecialPower LotusDisableVehicle
  Enum = SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK
  ReloadTime = 0
End
Object BinaryDataStream
  KindOf = IMMOBILE
End
Object EnemyStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object EnemyVehicle
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 10
End
Object Rider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object RiderCarrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = RiderChangeContain ModuleTag_Contain
    Rider1 = Rider RIDER1 WEAPON_RIDER1 STATUS_RIDER1 BikeCommandSet SET_NORMAL
    Slots = 1
    InitialPayload = Rider 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object Hacker
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = HackerDisable
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = HackerDisable
    StartAbilityRange = 150.0
    UnpackTime = 7300
    PackTime = 5133
    PreparationTime = 3000
    PersistentPrepTime = 333
    EffectDuration = 2000
    DisableFXParticleSystem = DisabledEffectBinaryShower0
    SpecialObject = BinaryDataStream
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
Object HackerZeroDuration
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = HackerDisable
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = HackerDisable
    StartAbilityRange = 150.0
    PreparationTime = 0
    EffectDuration = 0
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
Object HackerClearing
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = HackerDisable
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = HackerDisable
    StartAbilityRange = 150.0
    PreparationTime = 0
    EffectDuration = 300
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
Object Lotus
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = LotusDisableVehicle
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = LotusDisableVehicle
    StartAbilityRange = 150.0
    UnpackTime = 2000
    PackTime = 1000
    PreparationTime = 2000
    EffectDuration = 15000
    DisableFXParticleSystem = DisabledEffectBinaryShower0
    SpecialObject = BinaryDataStream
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
Object NonWeaponSpawner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 0
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = SpawnedSlave
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object WeaponSpawner
  KindOf = STRUCTURE IMMOBILE SPAWNS_ARE_THE_WEAPONS
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 0
    InitialBurst = 1
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = SpawnedSlave
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object SpawnedSlave
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A three-player game with no build lists or map objects.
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

fn module_of(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
        .expect("a SpecialAbilityUpdate")
}

fn ability(list: &ObjectList, object: usize) -> &SpecialAbility {
    let ModuleState::SpecialAbility(state) =
        &list.objects[object].modules[module_of(list, object)].state
    else {
        unreachable!("a SpecialAbilityUpdate")
    };
    state
}

/// A model condition as a bit, from the same name table the engine uses.
fn condition_bit(name: &str) -> u128 {
    let index = MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition");
    1 << index
}

/// The target's `DISABLED_HACKED` frame, if that disabledness is set.
fn disabled_until(list: &ObjectList, object: usize) -> Option<u32> {
    (list.objects[object].disabled_mask & (1 << DISABLED_HACKED) != 0)
        .then_some(list.objects[object].disabled_till_frame[DISABLED_HACKED])
}

/// The first rider of the object's first transport-style container.
fn contained_rider(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Transport(contain) => contain.contained.first().copied(),
            _ => None,
        })
}

/// The first live slave of the object's `SpawnBehavior`.
fn spawned_slave(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Spawn(spawn) => spawn.spawn_ids.iter().find_map(|&id| list.find(id)),
            _ => None,
        })
}

fn run_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    limit: u32,
    mut done: impl FnMut(&ObjectList) -> bool,
) -> bool {
    for _ in 0..limit {
        if done(list) {
            return true;
        }
        update_objects(list, ctx).unwrap();
    }
    done(list)
}

/// Run until `startPreparation` has set the stock preparation countdown.
fn run_to_preparation_start(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    frames: u32,
) {
    assert!(
        run_until(list, ctx, 400, |list| ability(list, object).prep_frames
            == frames),
        "the {frames}-frame preparation started"
    );
}

/// The module data of the template's `SpecialAbilityUpdate`, as parsed.
fn special_ability_data<'a>(
    ctx: &NewObjectContext<'a>,
    name: &[u8],
) -> &'a oxide_hour_data::module::SpecialAbilityUpdateModuleData {
    let template = ctx.things.find_index(name).expect("a template");
    ctx.things.templates[template]
        .behavior_modules
        .iter()
        .find_map(|nugget| match &ctx.things.module_data[nugget.data].data {
            ModuleData::SpecialAbilityUpdate(data) => Some(data),
            _ => None,
        })
        .expect("a SpecialAbilityUpdate")
}

#[test]
fn the_stock_times_and_the_data_stream_are_parsed() {
    with_game(|_list, ctx, _human, _computer| {
        let hacker = special_ability_data(ctx, b"Hacker");
        assert_eq!(hacker.preparation_frames, 90);
        assert_eq!(hacker.persistent_prep_frames, 10);
        assert_eq!(hacker.effect_duration, 60);
        assert_eq!(hacker.special_object_name, b"BinaryDataStream");

        let lotus = special_ability_data(ctx, b"Lotus");
        assert_eq!(lotus.preparation_frames, 60);
        assert_eq!(lotus.effect_duration, 450);
        assert_eq!(lotus.special_object_name, b"BinaryDataStream");
    });
}

#[test]
fn hacker_disables_an_enemy_structure_and_a_second_trigger_does_not_stack() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hacker = spawn(list, ctx, b"Hacker", human_team, [200.0, 200.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"EnemyStructure",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", building)
            .expect("the hacker's building disable is admitted");
        assert!(ability(list, hacker).active);

        run_to_preparation_start(list, ctx, hacker, 90);
        // `startPreparation` made the stream and set FIRING_A.
        let ids = ability(list, hacker).special_object_ids.clone();
        assert_eq!(ids.len(), 1);
        let stream = list.find(ids[0]).expect("the data stream");
        assert_eq!(
            list.objects[stream].template,
            template(ctx, b"BinaryDataStream")
        );
        assert_ne!(
            list.objects[hacker].module_conditions & condition_bit("FIRING_A"),
            0
        );
        assert_eq!(
            list.objects[hacker].module_conditions & condition_bit("UNPACKING"),
            0
        );
        assert_eq!(ability(list, hacker).packing, PackingState::Unpacked);
        assert_eq!(disabled_until(list, building), None);

        // The first trigger is 90 preparation frames after the start.
        let mut first_trigger = None;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            if disabled_until(list, building).is_some() {
                first_trigger = Some(ctx.frame - 1);
                break;
            }
        }
        let first = first_trigger.expect("the hacker disabled the building");
        assert_ne!(
            list.objects[building].disabled_mask & (1 << DISABLED_HACKED),
            0
        );
        assert_eq!(
            list.objects[building].disabled_till_frame[DISABLED_HACKED],
            first + 60,
            "EffectDuration 2000 ms is 60 frames"
        );
        // The stock ability is persistent: the trigger repeats after 333 ms
        // and the ability does not end.
        assert!(ability(list, hacker).active);
        assert_eq!(ability(list, hacker).prep_frames, 10);
        assert_eq!(ability(list, hacker).special_object_ids.len(), 1);

        // The next trigger replaces the frame instead of adding another
        // 60-frame duration to it.
        let first_end = first + 60;
        let mut second_trigger = None;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if list.objects[building].disabled_till_frame[DISABLED_HACKED] != first_end {
                second_trigger = Some(ctx.frame - 1);
                break;
            }
        }
        let second = second_trigger.expect("the persistent trigger repeated");
        assert_eq!(
            list.objects[building].disabled_till_frame[DISABLED_HACKED],
            second + 60
        );
        assert_ne!(
            list.objects[building].disabled_till_frame[DISABLED_HACKED],
            first_end + 60
        );
        assert_ne!(
            list.objects[building].disabled_mask & (1 << DISABLED_HACKED),
            0
        );
        assert_eq!(ability(list, hacker).special_object_ids.len(), 1);
    });
}

#[test]
fn an_allied_structure_aborts_without_a_stream_or_a_disable() {
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let hacker = spawn(list, ctx, b"Hacker", human_team, [200.0, 200.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"EnemyStructure",
            human_team,
            [250.0, 200.0, 0.0],
        );

        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", building)
            .expect("the hacker's building disable is admitted");
        assert!(ability(list, hacker).active);
        assert!(run_until(list, ctx, 500, |list| !ability(list, hacker).active));
        // The update's team check runs before the preparation starts, so the
        // countdown never begins and no stream is made.
        assert_eq!(ability(list, hacker).prep_frames, 0);
        assert_eq!(disabled_until(list, building), None);
        assert!(ability(list, hacker).special_object_ids.is_empty());
    });
}

#[test]
fn an_undetected_stealthed_structure_aborts_before_the_trigger() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hacker = spawn(list, ctx, b"Hacker", human_team, [200.0, 200.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"EnemyStructure",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", building).unwrap();
        run_to_preparation_start(list, ctx, hacker, 90);
        assert_eq!(ability(list, hacker).special_object_ids.len(), 1);

        list.objects[building].status |= status_bit("STEALTHED");
        list.objects[building].status &= !status_bit("DETECTED");
        update_objects(list, ctx).unwrap();

        // The abort is checked before the countdown, so no preparation frame
        // was spent and no disable was set; `endPreparation` killed the stream.
        assert!(!ability(list, hacker).active);
        assert_eq!(ability(list, hacker).prep_frames, 90);
        assert_eq!(disabled_until(list, building), None);
        assert!(ability(list, hacker).special_object_ids.is_empty());
    });
}

#[test]
fn black_lotus_disables_a_vehicle_for_the_stock_effect_duration() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        do_special_power_at_object(list, ctx, lotus, b"LotusDisableVehicle", vehicle)
            .expect("the vehicle disable is admitted");
        run_to_preparation_start(list, ctx, lotus, 60);
        assert_eq!(ability(list, lotus).special_object_ids.len(), 1);
        assert_ne!(
            list.objects[lotus].module_conditions & condition_bit("FIRING_A"),
            0
        );

        // The 60-frame preparation has one frame left; the trigger's disable
        // particle offset comes from the logic random stream.
        for _ in 0..59 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(ability(list, lotus).prep_frames, 1);
        let random_before = ctx.random.state();
        update_objects(list, ctx).unwrap();
        let trigger = ctx.frame - 1;
        assert!(
            disabled_until(list, vehicle).is_some(),
            "the vehicle was disabled"
        );
        assert_ne!(
            ctx.random.state(),
            random_before,
            "the disable particle offset draw comes from the logic stream"
        );
        assert_eq!(
            list.objects[vehicle].disabled_till_frame[DISABLED_HACKED],
            trigger + 450,
            "EffectDuration 15000 ms is 450 frames"
        );
        assert_ne!(
            list.objects[vehicle].disabled_mask & (1 << DISABLED_HACKED),
            0
        );
        // The non-persistent trigger ends preparation and kills the stream.
        assert!(ability(list, lotus).special_object_ids.is_empty());
    });
}

#[test]
fn black_lotus_disable_reaches_the_carriers_rider() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let carrier = spawn(
            list,
            ctx,
            b"RiderCarrier",
            computer_team,
            [250.0, 200.0, 0.0],
        );
        // `TransportContain::update` makes the initial payload on its first
        // update.
        let rider = (0..5)
            .find_map(|_| {
                update_objects(list, ctx).unwrap();
                contained_rider(list, carrier)
            })
            .expect("the carrier's rider");
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);

        do_special_power_at_object(list, ctx, lotus, b"LotusDisableVehicle", carrier).unwrap();
        run_to_preparation_start(list, ctx, lotus, 60);
        let mut trigger = None;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            if disabled_until(list, carrier).is_some() {
                trigger = Some(ctx.frame - 1);
                break;
            }
        }
        let trigger = trigger.expect("the carrier was disabled");
        let until = trigger + 450;
        assert_eq!(
            list.objects[carrier].disabled_till_frame[DISABLED_HACKED],
            until
        );
        assert_eq!(
            list.objects[rider].disabled_till_frame[DISABLED_HACKED],
            until
        );
        assert_ne!(
            list.objects[rider].disabled_mask & (1 << DISABLED_HACKED),
            0
        );

        // The finite frame ends on both: the carrier's clear leaves the
        // finite rider to its own frame-loop pass.
        while ctx.frame < until {
            update_objects(list, ctx).unwrap();
        }
        update_objects(list, ctx).unwrap();
        assert_eq!(disabled_until(list, carrier), None);
        assert_eq!(disabled_until(list, rider), None);
        assert_eq!(
            list.objects[carrier].disabled_till_frame[DISABLED_HACKED],
            0
        );
        assert_eq!(list.objects[rider].disabled_till_frame[DISABLED_HACKED], 0);
    });
}

#[test]
fn a_weapons_spawner_passes_the_finite_disable_to_its_slaves() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let spawner = spawn(
            list,
            ctx,
            b"WeaponSpawner",
            computer_team,
            [250.0, 200.0, 0.0],
        );
        let slave = (0..10)
            .find_map(|_| {
                update_objects(list, ctx).unwrap();
                spawned_slave(list, spawner)
            })
            .expect("the spawner's slave");
        let hacker = spawn(list, ctx, b"Hacker", human_team, [200.0, 200.0, 0.0]);

        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", spawner).unwrap();
        run_to_preparation_start(list, ctx, hacker, 90);
        let mut trigger = None;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            if disabled_until(list, spawner).is_some() {
                trigger = Some(ctx.frame - 1);
                break;
            }
        }
        let trigger = trigger.expect("the spawner was disabled");
        let until = trigger + 60;
        assert_eq!(
            list.objects[spawner].disabled_till_frame[DISABLED_HACKED],
            until
        );
        // `KINDOF_SPAWNS_ARE_THE_WEAPONS` passes the same finite frame on.
        assert_eq!(
            list.objects[slave].disabled_till_frame[DISABLED_HACKED],
            until
        );
        assert_ne!(
            list.objects[slave].disabled_mask & (1 << DISABLED_HACKED),
            0
        );
    });
}

#[test]
fn a_spawner_without_the_weapons_kind_does_not_disable_its_slaves() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let spawner = spawn(
            list,
            ctx,
            b"NonWeaponSpawner",
            computer_team,
            [250.0, 200.0, 0.0],
        );
        let slave = (0..10)
            .find_map(|_| {
                update_objects(list, ctx).unwrap();
                spawned_slave(list, spawner)
            })
            .expect("the spawner's slave");
        let hacker = spawn(list, ctx, b"Hacker", human_team, [200.0, 200.0, 0.0]);

        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", spawner).unwrap();
        run_to_preparation_start(list, ctx, hacker, 90);
        let mut trigger = None;
        for _ in 0..120 {
            update_objects(list, ctx).unwrap();
            if disabled_until(list, spawner).is_some() {
                trigger = Some(ctx.frame - 1);
                break;
            }
        }
        let trigger = trigger.expect("the spawner was disabled");
        assert_eq!(
            list.objects[spawner].disabled_till_frame[DISABLED_HACKED],
            trigger + 60
        );
        // Retail only propagates through `KINDOF_SPAWNS_ARE_THE_WEAPONS`, so
        // a supply center's slaves keep running.
        assert_eq!(disabled_until(list, slave), None);
        assert_eq!(list.objects[slave].disabled_till_frame[DISABLED_HACKED], 0);
    });
}

#[test]
fn black_lotus_aborts_a_vehicle_that_becomes_allied_during_preparation() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        let vehicle = spawn(
            list,
            ctx,
            b"EnemyVehicle",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        do_special_power_at_object(list, ctx, lotus, b"LotusDisableVehicle", vehicle).unwrap();
        run_to_preparation_start(list, ctx, lotus, 60);
        assert_eq!(ability(list, lotus).special_object_ids.len(), 1);

        list.objects[vehicle].team = human_team;
        update_objects(list, ctx).unwrap();
        assert!(ability(list, lotus).special_object_ids.is_empty());
        assert_eq!(disabled_until(list, vehicle), None);
        // The aborted ability still packs before it finishes.
        assert!(run_until(list, ctx, 120, |list| !ability(list, lotus).active));
        assert_eq!(disabled_until(list, vehicle), None);
    });
}

#[test]
fn a_zero_effect_duration_leaves_the_mask_clear_at_the_trigger_frame() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hacker = spawn(
            list,
            ctx,
            b"HackerZeroDuration",
            human_team,
            [200.0, 200.0, 0.0],
        );
        let building = spawn(
            list,
            ctx,
            b"EnemyStructure",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        // Start after a few idle frames so the trigger frame is not the
        // initial zero the target already stores.
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", building).unwrap();
        assert!(run_until(list, ctx, 10, |list| !ability(list, hacker).active));
        let trigger = ctx.frame - 1;
        assert_ne!(trigger, 0);
        assert_eq!(
            list.objects[building].disabled_till_frame[DISABLED_HACKED],
            trigger
        );
        // `setDisabledUntil` stores the frame but leaves the mask bit clear
        // when it is not in the future; `set_disabled_until` follows it.
        assert_eq!(disabled_until(list, building), None);
    });
}

/// `Object::checkDisabledStatus` through the real frame loop: the finite
/// frame is reached, the disabledness and mask are cleared, and the object is
/// no longer disabled.
#[test]
fn the_disable_clears_when_its_frame_is_reached() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let hacker = spawn(
            list,
            ctx,
            b"HackerClearing",
            human_team,
            [200.0, 200.0, 0.0],
        );
        let building = spawn(
            list,
            ctx,
            b"EnemyStructure",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", building).unwrap();
        let effect_duration = special_ability_data(ctx, b"HackerClearing").effect_duration;
        let mut disabled = None;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if let Some(until) = disabled_until(list, building) {
                disabled = Some((ctx.frame - 1, until));
                break;
            }
        }
        let (trigger, until) = disabled.expect("the building is disabled");
        assert_eq!(until, trigger + effect_duration);

        while ctx.frame < until {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(ctx.frame, until);
        update_objects(list, ctx).unwrap();
        assert_eq!(disabled_until(list, building), None);
        assert_eq!(
            list.objects[building].disabled_till_frame[DISABLED_HACKED],
            0
        );
    });
}
