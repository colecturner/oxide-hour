// `SPECIAL_INFANTRY_CAPTURE_BUILDING`: the flag-raising preparation, the
// every-frame recharge that only infantry capture does, the capture itself
// and the abort paths, through the real `SpecialAbilityUpdate` lifecycle.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{ModuleData, SpecialAbilityUpdateModuleData, MODEL_CONDITION_NAMES};
use iron_dunes_data::special_power::SPECIAL_POWER_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::capture::is_undetected_defector;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::special_ability::{PackingState, SpecialAbility};
use iron_dunes_logic::special_power::do_special_power_at_object;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
SpecialPower CaptureBuilding
  Enum = SPECIAL_INFANTRY_CAPTURE_BUILDING
  ReloadTime = 1000
End
SpecialPower LotusCapture
  Enum = SPECIAL_BLACKLOTUS_CAPTURE_BUILDING
  ReloadTime = 1000
End
SpecialPower HackerDisable
  Enum = SPECIAL_HACKER_DISABLE_BUILDING
  ReloadTime = 1000
End
SpecialPower StockRangerCapture
  Enum = SPECIAL_INFANTRY_CAPTURE_BUILDING
  ReloadTime = 15000
End
Object NeutralTechBuilding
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
Object GarrisonedTechBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Rifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Ranger
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = CaptureBuilding
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = CaptureBuilding
    StartAbilityRange = 150
    ; PreparationTime is milliseconds at 30 frames per second: 150 ms is
    ; the five-frame preparation this test exercises.
    PreparationTime = 150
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
    SpecialPowerTemplate = LotusCapture
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = LotusCapture
    StartAbilityRange = 150
    ; PreparationTime is milliseconds at 30 frames per second: 150 ms is
    ; the five-frame preparation this test exercises.
    PreparationTime = 150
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
    StartAbilityRange = 150
    ; PreparationTime is milliseconds at 30 frames per second: 150 ms is
    ; the five-frame preparation this test exercises.
    PreparationTime = 150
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
Object RangerStock
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = StockRangerCapture
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = StockRangerCapture
    StartAbilityRange = 5
    UnpackTime = 3000
    PreparationTime = 20000
    PackTime = 2000
    DoCaptureFX = Yes
    AwardXPForTriggering = 15
  End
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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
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

fn timer_ready_frame(list: &ObjectList, object: usize) -> Option<u32> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
            _ => None,
        })
}

/// A model condition as a bit, from the same name table the engine uses.
fn condition_bit(name: &str) -> u128 {
    let index = MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition");
    1 << index
}

/// The template's `SpecialAbilityUpdateModuleData`, as the INI parsed it.
fn special_ability_data<'a>(
    ctx: &NewObjectContext<'a>,
    name: &[u8],
) -> &'a SpecialAbilityUpdateModuleData {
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

fn neutral_team(ctx: &NewObjectContext<'_>) -> usize {
    ctx.players.players[0]
        .default_team
        .expect("the neutral player's team")
}

/// Step until the ability begins preparing, returning the frame it did.
fn step_to_preparation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> u32 {
    for _ in 0..10 {
        update_objects(list, ctx).unwrap();
        if ability(list, object).prep_frames != 0 {
            return ctx.frame - 1;
        }
    }
    panic!("the ability began its preparation");
}

#[test]
fn infantry_capture_takes_a_neutral_building_after_preparation() {
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let target_team = neutral_team(ctx);
        assert_ne!(human_team, target_team);
        let ranger = spawn(list, ctx, b"Ranger", human_team, [200.0, 200.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"NeutralTechBuilding",
            target_team,
            [250.0, 200.0, 0.0],
        );
        do_special_power_at_object(list, ctx, ranger, b"CaptureBuilding", building).unwrap();
        assert!(ability(list, ranger).active);

        let prepared_at = step_to_preparation(list, ctx, ranger);
        assert_eq!(ability(list, ranger).prep_frames, 5);
        assert_eq!(ability(list, ranger).packing, PackingState::Unpacked);
        // Infantry capture clears UNPACKING and raises a flag; Black Lotus
        // sets FIRING_A instead. The power restarted when preparation began.
        assert_ne!(
            list.objects[ranger].module_conditions & condition_bit("RAISING_FLAG"),
            0
        );
        assert_eq!(
            list.objects[ranger].module_conditions & condition_bit("FIRING_A"),
            0
        );
        assert_eq!(
            list.objects[ranger].module_conditions & condition_bit("UNPACKING"),
            0
        );
        assert_ne!(list.objects[ranger].status & status_bit("USING_ABILITY"), 0);
        assert_eq!(
            timer_ready_frame(list, ranger),
            Some(prepared_at + 30),
            "the power restarted when preparation began"
        );

        let mut captured_at = None;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if list.objects[building].team == human_team {
                captured_at = Some(ctx.frame - 1);
                break;
            }
        }
        assert!(captured_at.is_some(), "the building was captured");
        // `Object::defect` to the caster's default team, one frame of flash.
        assert_eq!(list.objects[building].team, human_team);
        assert_eq!(
            list.objects[building].team,
            ctx.players.players[human].default_team.unwrap()
        );
        assert!(ctx.teams.teams[human_team].members.contains(&building));
        assert!(!ctx.teams.teams[target_team].members.contains(&building));
        assert!(!ability(list, ranger).active);
        assert_eq!(list.objects[ranger].status & status_bit("USING_ABILITY"), 0);
        assert!(is_undetected_defector(list, building));
        // `defect(..., 1)`: the defector status is visible for exactly the
        // capture frame; its helper clears it on the next update.
        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, building));
    });
}

#[test]
fn infantry_capture_recharges_every_preparation_frame_and_black_lotus_only_on_trigger() {
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let target_team = neutral_team(ctx);
        let reload = ctx
            .special_powers
            .find(b"CaptureBuilding")
            .unwrap()
            .reload_time;
        // `ReloadTime` is milliseconds at 30 frames per second.
        assert_eq!(reload, 30);

        let ranger = spawn(list, ctx, b"Ranger", human_team, [200.0, 200.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"NeutralTechBuilding",
            target_team,
            [250.0, 200.0, 0.0],
        );
        do_special_power_at_object(list, ctx, ranger, b"CaptureBuilding", building).unwrap();
        let mut previous_prep = ability(list, ranger).prep_frames;
        let mut previous_ready = timer_ready_frame(list, ranger).unwrap();
        let mut preparation_frames = 0;
        let mut captured = false;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            let frame = ctx.frame - 1;
            let prep = ability(list, ranger).prep_frames;
            let ready = timer_ready_frame(list, ranger).unwrap();
            if previous_prep > 0 && prep > 0 {
                // `continuePreparation` ran this frame, so the power was
                // restarted from this frame.
                assert_eq!(
                    ready,
                    frame + reload,
                    "infantry capture restarts its power on preparation frame {frame}"
                );
                preparation_frames += 1;
            } else if previous_prep > 0 && prep == 0 {
                // The trigger frame: infantry capture does not reset here.
                assert_eq!(
                    ready, previous_ready,
                    "the trigger frame adds no reset on frame {frame}"
                );
                captured = true;
                break;
            }
            previous_prep = prep;
            previous_ready = ready;
        }
        assert!(captured, "the building was captured");
        // Five-frame preparation: four countdown frames keep restarting it.
        assert_eq!(preparation_frames, 4);

        // Black Lotus runs the same preparation branch but does not restart
        // its timer while preparing; `startPreparation` triggers it once and
        // `triggerAbilityEffect` does so again on completion.
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 300.0, 0.0]);
        let lotus_target = spawn(
            list,
            ctx,
            b"NeutralTechBuilding",
            target_team,
            [250.0, 300.0, 0.0],
        );
        let initial_ready = timer_ready_frame(list, lotus).unwrap();
        assert_eq!(initial_ready, ctx.frame + reload);
        do_special_power_at_object(list, ctx, lotus, b"LotusCapture", lotus_target).unwrap();
        let mut previous_prep = ability(list, lotus).prep_frames;
        let mut started_ready = None;
        let mut lotus_captured = false;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            let frame = ctx.frame - 1;
            let prep = ability(list, lotus).prep_frames;
            if previous_prep > 0 && prep > 0 {
                assert_eq!(
                    timer_ready_frame(list, lotus).unwrap(),
                    started_ready.expect("the preparation had started"),
                    "Black Lotus leaves its timer alone on preparation frame {frame}"
                );
            } else if previous_prep > 0 && prep == 0 {
                assert_eq!(
                    timer_ready_frame(list, lotus).unwrap(),
                    frame + reload,
                    "Black Lotus restarts its timer on the trigger frame"
                );
                lotus_captured = true;
                break;
            } else if prep > 0 {
                // `startPreparation`'s `markSpecialPowerTriggered`.
                let ready = timer_ready_frame(list, lotus).unwrap();
                assert_eq!(ready, frame + reload);
                started_ready = Some(ready);
            }
            previous_prep = prep;
        }
        assert!(lotus_captured, "Black Lotus captured the building");
    });
}

#[test]
fn an_already_owned_target_ends_the_capture_without_a_reset() {
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let ranger = spawn(list, ctx, b"Ranger", human_team, [200.0, 200.0, 0.0]);
        let ours = spawn(
            list,
            ctx,
            b"NeutralTechBuilding",
            human_team,
            [250.0, 200.0, 0.0],
        );
        let timer = timer_ready_frame(list, ranger).unwrap();
        do_special_power_at_object(list, ctx, ranger, b"CaptureBuilding", ours).unwrap();
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        assert!(!ability(list, ranger).active);
        assert_eq!(ability(list, ranger).packing, PackingState::None);
        assert_eq!(list.objects[ours].team, human_team);
        assert!(!is_undetected_defector(list, ours));
        assert_eq!(
            timer_ready_frame(list, ranger),
            Some(timer),
            "the aborted capture does not restart the power"
        );
    });
}

#[test]
fn a_garrisoned_target_is_emptied_and_a_riderless_one_defects() {
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let target_team = neutral_team(ctx);
        let garrison = spawn(
            list,
            ctx,
            b"GarrisonedTechBuilding",
            target_team,
            [300.0, 300.0, 0.0],
        );
        let rider = spawn(list, ctx, b"Rifleman", target_team, [300.0, 300.0, 0.0]);
        let module = list.objects[garrison]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .expect("a GarrisonContain");
        if let ModuleState::Garrison(state) = &mut list.objects[garrison].modules[module].state {
            state.contain.contained.push(rider);
        }
        list.set_contained_by(rider, Some(garrison));
        list.objects[rider].contained_by_frame = ctx.frame;
        list.objects[garrison].status |= status_bit("CAN_ATTACK");

        let ranger = spawn(list, ctx, b"Ranger", human_team, [250.0, 300.0, 0.0]);
        do_special_power_at_object(list, ctx, ranger, b"CaptureBuilding", garrison).unwrap();
        for _ in 0..20 {
            update_objects(list, ctx).unwrap();
        }
        // `removeAllContained(TRUE)` empties the garrison and leaves the
        // building with its owner; it is not set to the capturer's team.
        assert_eq!(list.objects[garrison].team, target_team);
        assert_eq!(list.objects[rider].contained_by, None);
        let ModuleState::Garrison(state) = &list.objects[garrison].modules[module].state else {
            unreachable!("a garrison");
        };
        assert!(state.contain.contained.is_empty());
        assert_eq!(list.objects[garrison].status & status_bit("CAN_ATTACK"), 0);
        assert!(!is_undetected_defector(list, garrison));
        assert!(!ability(list, ranger).active);

        // A target without a contain is not garrisonable and defects.
        let plain = spawn(
            list,
            ctx,
            b"NeutralTechBuilding",
            target_team,
            [400.0, 300.0, 0.0],
        );
        do_special_power_at_object(list, ctx, ranger, b"CaptureBuilding", plain).unwrap();
        let mut defected = false;
        for _ in 0..20 {
            update_objects(list, ctx).unwrap();
            if list.objects[plain].team == human_team {
                defected = true;
                break;
            }
        }
        assert!(defected, "the riderless building defected");
        assert!(is_undetected_defector(list, plain));
    });
}

#[test]
fn stock_ranger_times_parse_and_the_hacker_disable_is_admitted() {
    with_game(|list, ctx, human, _computer| {
        // `target/ini_dump/Data_INI_Object_americainfantry.ini:1032-1041`:
        // PreparationTime = 20000, and
        // `target/ini_dump/Data_INI_SpecialPower.ini:491-495`: ReloadTime =
        // 15000, in milliseconds at 30 frames per second.
        let stock = special_ability_data(ctx, b"RangerStock");
        assert_eq!(stock.preparation_frames, 600);
        let power = ctx.special_powers.find(b"StockRangerCapture").unwrap();
        assert_eq!(power.reload_time, 450);
        assert_eq!(
            SPECIAL_POWER_NAMES[power.power_type],
            "SPECIAL_INFANTRY_CAPTURE_BUILDING"
        );

        // `SPECIAL_HACKER_DISABLE_BUILDING` is admitted now; its own test
        // covers the data stream, the trigger and the abort paths.
        let human_team = ctx.players.players[human].default_team.unwrap();
        let hacker = spawn(list, ctx, b"Hacker", human_team, [200.0, 400.0, 0.0]);
        let target = spawn(
            list,
            ctx,
            b"NeutralTechBuilding",
            neutral_team(ctx),
            [250.0, 400.0, 0.0],
        );
        do_special_power_at_object(list, ctx, hacker, b"HackerDisable", target)
            .expect("the hacker's building disable is admitted");
        assert!(ability(list, hacker).active);
        assert_eq!(ability(list, hacker).prep_frames, 0);
    });
}

#[test]
fn a_new_capture_keeps_the_capturers_flash_phase() {
    // `m_captureFlashPhase` is set only by the constructor: a capturer's
    // next building flashes on from where its last capture left off, so
    // its ticks come where retail's do.
    with_game(|list, ctx, human, _computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let target_team = neutral_team(ctx);
        let ranger = spawn(list, ctx, b"Ranger", human_team, [200.0, 200.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"NeutralTechBuilding",
            target_team,
            [250.0, 200.0, 0.0],
        );
        let module = module_of(list, ranger);
        match &mut list.objects[ranger].modules[module].state {
            ModuleState::SpecialAbility(s) => s.capture_flash_phase = 7.25,
            _ => unreachable!("a special ability"),
        }
        do_special_power_at_object(list, ctx, ranger, b"CaptureBuilding", building).unwrap();
        assert!(ability(list, ranger).active);
        assert_eq!(ability(list, ranger).capture_flash_phase, 7.25);
    });
}
