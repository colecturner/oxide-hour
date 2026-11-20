//! `HackInternetAIUpdate`: unpacking, the cash cycle, packing before a
//! pending command runs, and the Internet Center's auto-hack.
//!
//! Reference values: `ChinaInfantry.ini:1329-1340` (`UnpackTime=7300`,
//! `PackTime=5133`, `CashUpdateDelay=2000`, `CashUpdateDelayFast=1800`,
//! cash `5/6/8/10`, `XpPerCashUpdate=1`,
//! `PackUnpackVariationFactor=0.5`) and
//! `FactionBuilding.ini:33993-34003` (`InternetHackContain`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::command_button::do_command_button;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiCommand, AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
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
Object ChinaInfantryHacker
  KindOf = INFANTRY MONEY_HACKER
  UnitSpecificSounds
    UnitPack = HackerPack
    UnitUnpack = HackerUnpack
    UnitCashPing = HackerCashPing
  End
  IsTrainable = Yes
  ExperienceRequired = 0 100 200 400
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = HackInternetAIUpdate ModuleTag_AI
    UnpackTime = 7300
    PackTime = 5133
    CashUpdateDelay = 2000
    CashUpdateDelayFast = 1800
    RegularCashAmount = 5
    VeteranCashAmount = 6
    EliteCashAmount = 8
    HeroicCashAmount = 10
    XpPerCashUpdate = 1
    PackUnpackVariationFactor = 0.5
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 12.0
End
Object ChinaRifleman
  KindOf = INFANTRY MONEY_HACKER
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object ChinaInternetCenter
  KindOf = STRUCTURE IMMOBILE FS_INTERNET_CENTER
  Body = StructureBody ModuleTag_Body
    MaxHealth = 2500.0
    InitialHealth = 2500.0
    SubdualDamageCap = 3000
    SubdualDamageHealRate = 30000
    SubdualDamageHealAmount = 3000
  End
  Behavior = InternetHackContain ModuleTag_Contain
    PassengersAllowedToFire = No
    Slots = 8
    ScatterNearbyOnExit = No
    HealthRegen%PerSec = 10
    DamagePercentToUnits = 50%
    AllowInsideKindOf = MONEY_HACKER
    ExitDelay = 500
    NumberOfExitPaths = 1
    GoAggressiveOnExit = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 50.0
  GeometryMinorRadius = 50.0
  GeometryHeight = 36.0
End
CommandButton Command_ChinaInfantryHackerInternetHack
  Command = HACK_INTERNET
  Options = NEED_TARGET_POS
End
CommandButton Command_Stop
  Command = STOP
End
CommandSet HackerSet
  1 = Command_ChinaInfantryHackerInternetHack
End
";

fn no_factor_objects() -> String {
    OBJECTS.replace(
        "PackUnpackVariationFactor = 0.5",
        "PackUnpackVariationFactor = 0",
    )
}

fn side(keys: &mut oxide_hour_core::name_key::NameKeyGenerator, name: &str) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(b"playerIsHuman", DictValue::Bool(true));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionChina".into()),
    );
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn with_game<F>(objects: &str, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(objects.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList {
        sides: vec![side(&mut keys, ""), side(&mut keys, "Player_1")],
        teams: Vec::new(),
    };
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
    let team = players.players[1].default_team.expect("Player_1's team");

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    // The test objects clear no shroud, and a human's unit may not enter
    // what is fogged for it (`isObjectShroudedForAction`): every player
    // sees the whole map.
    for player in 0..ctx.players.players.len() {
        list.partition.reveal_map_for_player_permanently(player);
    }
    let button = ctx
        .commands
        .find_button(b"Command_ChinaInfantryHackerInternetHack")
        .expect("the HACK_INTERNET button");
    f(&mut list, &mut ctx, team, button);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|module| matches!(module.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn state(list: &ObjectList, object: usize) -> &AiStateId {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    &ai.machine.as_ref().expect("a machine").state
}

fn frames(list: &ObjectList, object: usize) -> Option<u32> {
    match state(list, object) {
        AiStateId::HackInternetUnpacking { frames_remaining }
        | AiStateId::HackInternet { frames_remaining }
        | AiStateId::HackInternetPacking { frames_remaining } => Some(*frames_remaining),
        _ => None,
    }
}

fn is_idle(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai.is_idle()
}

fn source(list: &ObjectList, object: usize) -> CommandSource {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai.last_command_source
}

fn pending(list: &ObjectList, object: usize) -> Option<(AiCommand, CommandSource)> {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai.hack_pending.clone()
}

fn goal_position(list: &ObjectList, object: usize) -> [f32; 3] {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai.machine.as_ref().expect("a machine").goal_position
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames: usize) {
    for _ in 0..frames {
        update_objects(list, ctx).unwrap();
    }
}

/// `Random::new(1)`'s first real draw between 0.5 and 1.5: `0.83438599`,
/// so 219 unpack frames become 182.
#[test]
fn hack_button_enters_unpacking() {
    with_game(OBJECTS, |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        // A unit already in the world updates every frame; a unit made and
        // ordered in the same frame first updates the next one.
        run(list, ctx, 1);
        *ctx.random = Random::new(1);
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        assert_eq!(frames(list, hacker), Some(182));
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetUnpacking { .. }
        ));
        run(list, ctx, 182);
        assert_eq!(frames(list, hacker), Some(0));
        run(list, ctx, 1);
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternet { .. }
        ));
        assert_eq!(frames(list, hacker), Some(60));
    });
}

/// Factor zero: 219 unpack frames, then 60 cash frames, then the payout.
#[test]
fn unpack_then_cash_normal_delay() {
    with_game(&no_factor_objects(), |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        let player = 1;
        ctx.players.players[player].money = 0;
        ctx.players.players[player].money_earned = 0;
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        run(list, ctx, 219);
        assert_eq!(frames(list, hacker), Some(0));
        run(list, ctx, 1);
        assert_eq!(frames(list, hacker), Some(60));
        run(list, ctx, 60);
        assert_eq!(frames(list, hacker), Some(0));
        assert_eq!(ctx.players.players[player].money, 0);
        run(list, ctx, 1);
        assert_eq!(ctx.players.players[player].money, 5);
        assert_eq!(ctx.players.players[player].money_earned, 5);
        assert_eq!(list.objects[hacker].experience, 1);
        assert_eq!(frames(list, hacker), Some(60));
        run(list, ctx, 60);
        run(list, ctx, 1);
        assert_eq!(ctx.players.players[player].money, 10);
    });
}

/// `UnpackingState::onEnter` and each cash cycle say the hacker's
/// per-unit `UnitUnpack` and `UnitCashPing`, following it.
#[test]
fn unpacking_and_each_cash_cycle_sound_their_per_unit_sounds() {
    use oxide_hour_logic::fx_events::FxEvent;
    with_game(&no_factor_objects(), |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        let id = list.objects[hacker].id;
        let mut sounds: Vec<Vec<u8>> = Vec::new();
        let mut take = |list: &mut ObjectList| {
            for e in list.fx_events.drain() {
                if let FxEvent::Sound {
                    event,
                    object: Some(o),
                    ..
                } = e
                {
                    if o == id && event.starts_with(b"Hacker") {
                        sounds.push(event);
                    }
                }
            }
        };
        list.fx_events.clear();
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        take(list);
        for _ in 0..(220 + 61 + 61) {
            run(list, ctx, 1);
            take(list);
        }
        assert_eq!(
            sounds,
            vec![
                b"HackerUnpack".to_vec(),
                b"HackerCashPing".to_vec(),
                b"HackerCashPing".to_vec()
            ]
        );
    });
}

/// `InternetHackContain::onContaining` starts the hack as the rider goes
/// in; contained, the cash delay is the fast one (54 frames).
#[test]
fn internet_center_autohacks_fast() {
    with_game(&no_factor_objects(), |list, ctx, team, _button| {
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [160.0, 100.0, 0.0]);
        let player = 1;
        ctx.players.players[player].money = 0;
        let module = ai_module(list, hacker);
        moving::ai_enter(list, ctx, hacker, module, center, CommandSource::Player).unwrap();
        let mut used = 0;
        while list.objects[hacker].contained_by != Some(center) && used < 900 {
            run(list, ctx, 1);
            used += 1;
        }
        assert!(used < 900);
        assert_eq!(list.objects[hacker].contained_by, Some(center));
        assert_eq!(frames(list, hacker), Some(219));
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetUnpacking { .. }
        ));
        run(list, ctx, 219);
        run(list, ctx, 1);
        assert_eq!(frames(list, hacker), Some(54));
        run(list, ctx, 54);
        assert_eq!(ctx.players.players[player].money, 0);
        run(list, ctx, 1);
        assert_eq!(ctx.players.players[player].money, 5);
        assert_eq!(frames(list, hacker), Some(54));
        run(list, ctx, 54);
        run(list, ctx, 1);
        assert_eq!(ctx.players.players[player].money, 10);
    });
}

/// A command while hacking packs first (PACKING, the command source
/// hard-coded to the AI), then runs with the command's own source.
#[test]
fn packing_replays_pending_move() {
    with_game(&no_factor_objects(), |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        run(list, ctx, 220);
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternet { .. }
        ));
        let module = ai_module(list, hacker);
        moving::ai_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [200.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetPacking { .. }
        ));
        assert_eq!(frames(list, hacker), Some(154));
        assert_eq!(source(list, hacker), CommandSource::Ai);
        run(list, ctx, 154);
        assert_eq!(frames(list, hacker), Some(0));
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
        assert!(!is_idle(list, hacker));
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::MoveTo(_)));
        assert_eq!(source(list, hacker), CommandSource::Player);
    });
}

/// A missing heroic entry falls through to the regular amount;
/// `HackInternetState::update` only defaults to one when all are zero.
#[test]
fn veterancy_cash_falls_through_zero_entries() {
    let objects = no_factor_objects()
        .replace("VeteranCashAmount = 6", "VeteranCashAmount = 0")
        .replace("EliteCashAmount = 8", "EliteCashAmount = 0")
        .replace("HeroicCashAmount = 10", "HeroicCashAmount = 0");
    with_game(&objects, |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        list.objects[hacker].veterancy_level = 3;
        let player = 1;
        ctx.players.players[player].money = 0;
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        run(list, ctx, 280);
        assert_eq!(ctx.players.players[player].money, 0);
        run(list, ctx, 1);
        assert_eq!(ctx.players.players[player].money, 5);
    });
}

/// The stock 0.5 factor through the Internet Center: clearing the enter
/// state draws no idle sleep offset, so the unpack variation is the
/// first logic draw (0.83438599) and 219 frames become 182.
#[test]
fn internet_center_autohacks_with_stock_variation() {
    with_game(OBJECTS, |list, ctx, team, _button| {
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [160.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        moving::ai_enter(list, ctx, hacker, module, center, CommandSource::Player).unwrap();
        let mut used = 0;
        while list.objects[hacker].contained_by != Some(center) && used < 900 {
            // Isolate the containing frame's logic draws.
            *ctx.random = Random::new(1);
            run(list, ctx, 1);
            used += 1;
        }
        assert!(used < 900);
        assert_eq!(list.objects[hacker].contained_by, Some(center));
        assert_eq!(frames(list, hacker), Some(182));
    });
}

/// A generic `AIUpdateInterface` rider is not a hacker: the original
/// clears and finds no `HackInternetAIUpdate`, so it never hacks or pays.
#[test]
fn a_non_hacker_rider_does_not_hack() {
    with_game(&no_factor_objects(), |list, ctx, team, _button| {
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"ChinaRifleman", team, [160.0, 100.0, 0.0]);
        let player = 1;
        ctx.players.players[player].money = 0;
        let module = ai_module(list, rider);
        moving::ai_enter(list, ctx, rider, module, center, CommandSource::Player).unwrap();
        let mut used = 0;
        while list.objects[rider].contained_by != Some(center) && used < 900 {
            run(list, ctx, 1);
            used += 1;
        }
        assert!(used < 900);
        run(list, ctx, 300);
        assert_eq!(frames(list, rider), None);
        assert_eq!(ctx.players.players[player].money, 0);
    });
}

/// A command issued after the pack has finished but before the next
/// update clears the old pending command before the base dispatch.
#[test]
fn a_new_command_in_the_idle_window_clears_the_pending_one() {
    with_game(&no_factor_objects(), |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        run(list, ctx, 220);
        let module = ai_module(list, hacker);
        moving::ai_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [200.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        run(list, ctx, 155);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
        assert!(pending(list, hacker).is_some());
        assert!(!is_idle(list, hacker));
        moving::ai_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [100.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(pending(list, hacker).is_none());
        assert!(matches!(state(list, hacker), AiStateId::MoveTo(_)));
        assert_eq!(goal_position(list, hacker), [100.0, 200.0, 0.0]);
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::MoveTo(_)));
        assert_eq!(goal_position(list, hacker), [100.0, 200.0, 0.0]);
    });
}

/// A STOP kept while hacking replays with the player's source, not the
/// hard-coded AI source used to start the pack.
#[test]
fn pending_stop_replays_with_its_source() {
    with_game(&no_factor_objects(), |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        run(list, ctx, 220);
        let stop = ctx.commands.find_button(b"Command_Stop").expect("STOP");
        do_command_button(list, ctx, hacker, stop, CommandSource::Player).unwrap();
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetPacking { .. }
        ));
        assert_eq!(frames(list, hacker), Some(154));
        run(list, ctx, 154);
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
        assert!(!is_idle(list, hacker));
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
        assert_eq!(source(list, hacker), CommandSource::Player);
        assert!(is_idle(list, hacker));
    });
}

/// `DISABLED_HACKED` returns before the timer moves: the cycle freezes
/// until the disabledness clears.
#[test]
fn hacked_freezes_the_cash_cycle() {
    with_game(&no_factor_objects(), |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        let player = 1;
        ctx.players.players[player].money = 0;
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        run(list, ctx, 220);
        assert_eq!(frames(list, hacker), Some(60));
        oxide_hour_logic::properties::set_disabled(list, hacker, 1, ctx);
        run(list, ctx, 100);
        assert_eq!(frames(list, hacker), Some(60));
        assert_eq!(ctx.players.players[player].money, 0);
        oxide_hour_logic::properties::clear_disabled(list, hacker, 1, ctx);
        run(list, ctx, 60);
        assert_eq!(ctx.players.players[player].money, 0);
        run(list, ctx, 1);
        assert_eq!(ctx.players.players[player].money, 5);
    });
}

/// A contained hacker's pack time is 0, but the variation is still drawn
/// and the command is kept; the pack ends after one update and the move
/// is refused while `DISABLED_HELD`.
#[test]
fn a_contained_hacker_packs_in_zero_time() {
    with_game(&no_factor_objects(), |list, ctx, team, _button| {
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [160.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        moving::ai_enter(list, ctx, hacker, module, center, CommandSource::Player).unwrap();
        let mut used = 0;
        while list.objects[hacker].contained_by != Some(center) && used < 900 {
            run(list, ctx, 1);
            used += 1;
        }
        assert!(used < 900);
        run(list, ctx, 219);
        run(list, ctx, 1);
        assert_eq!(frames(list, hacker), Some(54));
        moving::ai_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [100.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetPacking { .. }
        ));
        assert_eq!(frames(list, hacker), Some(0));
        assert!(matches!(
            pending(list, hacker),
            Some((AiCommand::MoveTo(_), CommandSource::Player))
        ));
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
        assert!(pending(list, hacker).is_none());
    });
}

/// A second command while packing replaces the first pending one without
/// restarting the pack, and the replacement is what replays.
#[test]
fn a_command_replaces_one_pending_while_packing() {
    with_game(&no_factor_objects(), |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        run(list, ctx, 220);
        let module = ai_module(list, hacker);
        moving::ai_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [200.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        run(list, ctx, 10);
        assert_eq!(frames(list, hacker), Some(144));
        moving::ai_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [100.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(frames(list, hacker), Some(144));
        assert!(matches!(
            pending(list, hacker),
            Some((AiCommand::MoveTo(pos), CommandSource::Player)) if pos == [100.0, 200.0, 0.0]
        ));
        run(list, ctx, 144);
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
        run(list, ctx, 1);
        assert!(matches!(state(list, hacker), AiStateId::MoveTo(_)));
        assert_eq!(goal_position(list, hacker), [100.0, 200.0, 0.0]);
    });
}

/// All cash entries zero: the original's `default` pays one dollar.
#[test]
fn all_zero_cash_entries_pay_one() {
    let objects = no_factor_objects()
        .replace("RegularCashAmount = 5", "RegularCashAmount = 0")
        .replace("VeteranCashAmount = 6", "VeteranCashAmount = 0")
        .replace("EliteCashAmount = 8", "EliteCashAmount = 0")
        .replace("HeroicCashAmount = 10", "HeroicCashAmount = 0");
    with_game(&objects, |list, ctx, team, button| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        run(list, ctx, 1);
        let player = 1;
        ctx.players.players[player].money = 0;
        do_command_button(list, ctx, hacker, button, CommandSource::Player).unwrap();
        run(list, ctx, 220);
        run(list, ctx, 60);
        assert_eq!(ctx.players.players[player].money, 0);
        run(list, ctx, 1);
        assert_eq!(ctx.players.players[player].money, 1);
    });
}

/// `orderAllPassengersToHackInternet` on an un-subdued center: each
/// `MONEY_HACKER` rider is told to hack again. A rider already hacking
/// packs first (zero time when contained), then replays the hack.
#[test]
fn un_subdual_orders_contained_hackers_to_hack_again() {
    with_game(&no_factor_objects(), |list, ctx, team, _button| {
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [160.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        moving::ai_enter(list, ctx, hacker, module, center, CommandSource::Player).unwrap();
        let mut used = 0;
        while list.objects[hacker].contained_by != Some(center) && used < 900 {
            run(list, ctx, 1);
            used += 1;
        }
        assert!(used < 900);
        run(list, ctx, 220);
        assert_eq!(frames(list, hacker), Some(54));
        oxide_hour_logic::contain::order_all_passengers_to_hack_internet(list, ctx, center)
            .unwrap();
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetPacking { .. }
        ));
        assert_eq!(frames(list, hacker), Some(0));
        run(list, ctx, 2);
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetUnpacking { .. }
        ));
        // The replay runs before the base update, which then decrements.
        assert_eq!(frames(list, hacker), Some(218));
    });
}

/// Subduing an Internet Center tells its riders to idle
/// (`ActiveBody::onSubdualChange`), so contained hackers pack and stop
/// earning cash until they are told to hack again.
#[test]
fn subduing_an_internet_center_idles_its_hackers() {
    with_game(&no_factor_objects(), |list, ctx, team, _button| {
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [160.0, 100.0, 0.0]);
        let player = 1;
        ctx.players.players[player].money = 0;
        let module = ai_module(list, hacker);
        moving::ai_enter(list, ctx, hacker, module, center, CommandSource::Player).unwrap();
        let mut used = 0;
        while list.objects[hacker].contained_by != Some(center) && used < 900 {
            run(list, ctx, 1);
            used += 1;
        }
        assert!(used < 900);
        run(list, ctx, 220);
        assert_eq!(frames(list, hacker), Some(54));
        let damage_type = DAMAGE_TYPE_NAMES
            .iter()
            .position(|&n| n == "SUBDUAL_BUILDING")
            .expect("a subdual damage type");
        attempt_damage(
            list,
            ctx,
            center,
            &DamageInfo {
                damage_type,
                death_type: 0,
                source: None,
                amount: 3000.0,
                kill: false,
                status_type: 0,
            },
        )
        .unwrap();
        assert_ne!(list.objects[center].disabled_mask & (1 << 10), 0);
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetPacking { .. }
        ));
        assert_eq!(frames(list, hacker), Some(0));
        run(list, ctx, 2);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
        run(list, ctx, 200);
        assert_eq!(ctx.players.players[player].money, 0);
        assert!(matches!(state(list, hacker), AiStateId::Idle));
    });
}

/// A pending exit keeps the script's named container and source through
/// the pack and replay (`AICommandParms::m_obj` and `m_cmdSource`).
#[test]
fn a_pending_exit_keeps_its_source_and_target() {
    with_game(&no_factor_objects(), |list, ctx, team, _button| {
        let center = spawn(list, ctx, b"ChinaInternetCenter", team, [160.0, 100.0, 0.0]);
        let other = spawn(list, ctx, b"ChinaInternetCenter", team, [60.0, 100.0, 0.0]);
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [160.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        moving::ai_enter(list, ctx, hacker, module, center, CommandSource::Player).unwrap();
        let mut used = 0;
        while list.objects[hacker].contained_by != Some(center) && used < 900 {
            run(list, ctx, 1);
            used += 1;
        }
        assert!(used < 900);
        run(list, ctx, 220);
        assert_eq!(frames(list, hacker), Some(54));
        let other_id = list.objects[other].id;
        oxide_hour_logic::ai::deliver::ai_exit_from(
            list,
            ctx,
            hacker,
            module,
            CommandSource::Script,
            Some(other_id),
        )
        .unwrap();
        assert!(matches!(
            state(list, hacker),
            AiStateId::HackInternetPacking { .. }
        ));
        assert!(matches!(
            pending(list, hacker),
            Some((AiCommand::Exit { target: Some(goal) }, CommandSource::Script)) if goal == other_id
        ));
        run(list, ctx, 2);
        // The replay reaches the script's named container; it is not the
        // rider's own, so the exit state immediately fails to idle, but
        // the source applied by `privateExit` remains.
        assert_eq!(source(list, hacker), CommandSource::Script);
        assert!(pending(list, hacker).is_none());
    });
}
