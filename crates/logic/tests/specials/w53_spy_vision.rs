// `SpyVisionUpdate` through its real entry points: the stock
// `SpyVisionSpecialPower` activation (BaseDuration 3000 ms = 90 frames,
// BonusDurationPerCaptured 10000 ms = 300 frames, MaxDuration 240000 ms),
// its update/wake schedule and the self-powered internet-center timers
// (`SelfPoweredDuration` 20000 ms = 600 frames, `SelfPoweredInterval`
// 240000 ms = 7200 frames), the saboteur's
// `SabotageInternetCenterCrateCollide` disable (SabotageDuration 15000 ms =
// 450 frames), and the capture switch. Shroud is observed through the
// partition's cells, not the client display/radar.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::{ModuleData, SpyVisionUpdateModuleData};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::capture::set_team;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{spy_vision, ModuleKind, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition::{self, CellShroudStatus};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::special_power::do_special_power;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::update::UPDATE_SLEEP_FOREVER;
use oxide_hour_logic::upgrade::on_build_complete;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const SABOTAGE_FRAMES: u32 = 450;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SpyPower
  ReloadTime = 3000
End
Upgrade Upgrade_ChinaSatelliteHackOne
End
Upgrade Upgrade_ChinaSatelliteHackTwo
End
Object SpyTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpyVisionSpecialPower SpyTag_1
    SpecialPowerTemplate = SpyPower
    BaseDuration = 3000
    BonusDurationPerCaptured = 10000
    MaxDuration = 240000
  End
  Behavior = SpyVisionUpdate SpyTag_2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  ShroudClearingRange = 50
End
Object SpyMinion
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  ShroudClearingRange = 40
End
Object FoeTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  ShroudClearingRange = 50
End
Object OtherTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  ShroudClearingRange = 50
End
Object ChinaInternetCenter
  KindOf = STRUCTURE IMMOBILE FS_INTERNET_CENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = InternetHackContain ModuleTag_Contain
    Slots = 2
  End
  Behavior = SpyVisionUpdate ModuleTag_15
    NeedsUpgrade = Yes
    SelfPowered = Yes
    SpyOnKindof = COMMANDCENTER
    TriggeredBy = Upgrade_ChinaSatelliteHackOne
  End
  Behavior = SpyVisionUpdate ModuleTag_16
    NeedsUpgrade = Yes
    SelfPowered = Yes
    SelfPoweredDuration = 20000
    SelfPoweredInterval = 240000
    TriggeredBy = Upgrade_ChinaSatelliteHackTwo
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  ShroudClearingRange = 50
End
Object HackLab
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_ChinaSatelliteHackTwo
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object GLAInfantrySaboteur
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SabotageInternetCenterCrateCollide SabotageTag_Internet
    BuildingPickup = Yes
    SabotageDuration = 15000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
End
";

/// A flat 200 by 200 map with four players: neutral 0, Spy 1, Foe 2 and
/// Other 3. Spy and Foe are enemies; Other is neutral to both.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, [usize; 3]),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [
        ("", false),
        ("Spy Player", true),
        ("Foe Player", false),
        ("Other Player", false),
    ] {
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
    let owners = [1, 2, 3];
    assert_eq!(players.players[owners[0]].name, b"Spy Player");
    assert_eq!(players.players[owners[1]].name, b"Foe Player");
    assert_eq!(players.players[owners[2]].name, b"Other Player");
    players.players[owners[0]]
        .relations
        .insert(owners[1], Relationship::Enemies);
    players.players[owners[1]]
        .relations
        .insert(owners[0], Relationship::Enemies);

    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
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
        frame: 100,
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
    f(&mut list, &mut ctx, owners);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[player].default_team.unwrap();
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

/// The `SpyVisionUpdate` module whose data has the given self-powered
/// interval (`0` for a plain one). A stock internet center has two.
fn spy_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    interval: u32,
) -> usize {
    (0..list.objects[object].modules.len())
        .find(|&module| {
            matches!(
                list.objects[object].modules[module].state,
                ModuleState::SpyVision(_)
            ) && spy_data(list, ctx, object, module).self_powered_interval == interval
        })
        .expect("a SpyVisionUpdate")
}

fn spy_data(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> SpyVisionUpdateModuleData {
    let things = ctx.things;
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        panic!("a behavior module");
    };
    let nugget = &things.templates[list.objects[object].template].behavior_modules[i];
    match &things.module_data[nugget.data].data {
        ModuleData::SpyVisionUpdate(data) => data.clone(),
        _ => panic!("a SpyVisionUpdate"),
    }
}

fn spy_state(list: &ObjectList, object: usize, module: usize) -> &spy_vision::SpyVision {
    match &list.objects[object].modules[module].state {
        ModuleState::SpyVision(state) => state,
        _ => panic!("a SpyVisionUpdate"),
    }
}

fn shroud_at(list: &ObjectList, pos: [f32; 3], player: usize) -> CellShroudStatus {
    let (x, y) = list.partition.world_to_cell(pos[0], pos[1]);
    let cell = list.partition.cell_at(x, y).expect("the cell");
    list.partition.cells[cell].shroud_status(player)
}

fn set_ai_goal(list: &mut ObjectList, object: usize, goal: u32) {
    let module = pathfind::ai_module(list, object).expect("an AI");
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        panic!("an AI module");
    };
    ai.machine.as_mut().expect("an AI machine").goal_object = goal;
}

#[test]
fn the_special_power_activates_spy_vision_for_enemies_and_wakes_at_the_duration() {
    with_game(|list, ctx, [spy, foe, other]| {
        let source = spawn(list, ctx, spy, b"SpyTower", [40.0, 40.0, 0.0]);
        let enemy = spawn(list, ctx, foe, b"FoeTower", [180.0, 160.0, 0.0]);
        let neutral = spawn(list, ctx, other, b"OtherTower", [40.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        assert_ne!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear,
            "the enemy tower starts unspied"
        );

        do_special_power(list, ctx, source, b"SpyPower").unwrap();

        // BaseDuration 3000 ms is 90 frames.
        let module = spy_module(list, ctx, source, 0);
        let state = spy_state(list, source, module);
        assert!(state.currently_active);
        assert_eq!(state.deactivate_frame, 190);
        assert_eq!(
            list.objects[source].modules[module]
                .update
                .expect("an update module")
                .next_call_frame(),
            190,
            "the module wakes at the deactivation frame"
        );
        assert_eq!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear,
            "the spy sees through the enemy tower's eyes"
        );
        assert_ne!(
            shroud_at(list, list.objects[neutral].position, spy),
            CellShroudStatus::Clear,
            "a neutral player is not an enemy"
        );
    });
}

#[test]
fn the_deactivation_frame_turns_vision_off_and_the_unlook_lingers() {
    with_game(|list, ctx, [spy, foe, _other]| {
        let source = spawn(list, ctx, spy, b"SpyTower", [40.0, 40.0, 0.0]);
        let enemy = spawn(list, ctx, foe, b"FoeTower", [180.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_special_power(list, ctx, source, b"SpyPower").unwrap();
        let module = spy_module(list, ctx, source, 0);
        let data = spy_data(list, ctx, source, module);
        assert_eq!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear
        );

        ctx.frame = 190;
        assert_eq!(
            spy_vision::update(list, ctx, source, module, &data),
            UPDATE_SLEEP_FOREVER
        );
        let state = spy_state(list, source, module);
        assert!(!state.currently_active);
        assert_eq!(state.deactivate_frame, 0);

        // `queueUndoShroudReveal` holds the look for the unlook persistence
        // (30 frames by default), so the reveal is still there now.
        partition::update(list, ctx).unwrap();
        assert_eq!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear,
            "the unlook is still queued"
        );
        ctx.frame = 190 + 31;
        partition::update(list, ctx).unwrap();
        assert_ne!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear,
            "the queued unlook has run"
        );
    });
}

#[test]
fn a_moving_spied_object_carries_the_reveal_to_its_new_cell() {
    with_game(|list, ctx, [spy, foe, _other]| {
        let source = spawn(list, ctx, spy, b"SpyTower", [40.0, 40.0, 0.0]);
        let enemy = spawn(list, ctx, foe, b"FoeTower", [180.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_special_power(list, ctx, source, b"SpyPower").unwrap();
        assert_eq!(list.objects[enemy].vision_spied_mask, 1 << spy);
        assert_eq!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear
        );

        set_position(list, ctx, enemy, [180.0, 40.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        assert_eq!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear,
            "`Object::look` re-adds the spied mask where the object now is"
        );
        assert_eq!(list.objects[enemy].vision_spied_by[spy], 1);
    });
}

#[test]
fn deleting_an_active_source_clears_the_spied_marks() {
    with_game(|list, ctx, [spy, foe, _other]| {
        let source = spawn(list, ctx, spy, b"SpyTower", [40.0, 40.0, 0.0]);
        let enemy = spawn(list, ctx, foe, b"FoeTower", [180.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_special_power(list, ctx, source, b"SpyPower").unwrap();
        assert_eq!(list.objects[enemy].vision_spied_mask, 1 << spy);

        destroy_object(list, ctx, source).unwrap();

        assert_eq!(list.objects[enemy].vision_spied_by[spy], 0);
        assert_eq!(list.objects[enemy].vision_spied_mask, 0);
        assert!(!spy_state(list, source, spy_module(list, ctx, source, 0)).currently_active);
    });
}

#[test]
fn the_frame_dispatch_calls_the_spy_vision_update_at_its_wake_frame() {
    with_game(|list, ctx, [spy, foe, _other]| {
        let source = spawn(list, ctx, spy, b"SpyTower", [40.0, 40.0, 0.0]);
        let enemy = spawn(list, ctx, foe, b"FoeTower", [180.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_special_power(list, ctx, source, b"SpyPower").unwrap();
        let module = spy_module(list, ctx, source, 0);
        assert!(spy_state(list, source, module).currently_active);
        assert_eq!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear
        );

        ctx.frame = 190;
        frame::update_sleepy_modules(list, ctx).unwrap();

        assert!(!spy_state(list, source, module).currently_active);
        assert_eq!(
            list.objects[source].modules[module]
                .update
                .expect("an update module")
                .next_call_frame(),
            UPDATE_SLEEP_FOREVER
        );
    });
}

#[test]
fn the_upgrade_activates_a_needs_upgrade_self_powered_module() {
    with_game(|list, ctx, [_spy, foe, _other]| {
        let center = spawn(list, ctx, foe, b"ChinaInternetCenter", [100.0, 100.0, 0.0]);
        let lab = spawn(list, ctx, foe, b"HackLab", [140.0, 100.0, 0.0]);
        let module = spy_module(list, ctx, center, 7200);
        assert!(!spy_state(list, center, module).currently_active);

        // `GrantUpgradeCreate` completes `Upgrade_ChinaSatelliteHackTwo`,
        // whose module activates for `SelfPoweredDuration` (600 frames).
        on_build_complete(list, lab, ctx).unwrap();

        let state = spy_state(list, center, module);
        assert!(state.currently_active);
        assert_eq!(state.deactivate_frame, 100 + 600);
        assert_eq!(
            list.objects[center].modules[module]
                .update
                .expect("an update module")
                .next_call_frame(),
            100 + 600
        );
        // The other TriggeredBy upgrade did not fire.
        let other = spy_module(list, ctx, center, 0);
        assert!(!spy_state(list, center, other).currently_active);
    });
}

/// Retail's `SpyVisionUpdate::xfer` leaves out its upgrade mux; the port's
/// extras carry it, so a load remembers the module already fired and the
/// player's next upgrade does not fire it a second time.
#[test]
fn a_save_keeps_that_the_upgrade_already_fired() {
    use oxide_hour_core::xfer::{XferLoad, XferSave};
    use std::io::Cursor;
    with_game(|list, ctx, [_spy, foe, _other]| {
        let center = spawn(list, ctx, foe, b"ChinaInternetCenter", [100.0, 100.0, 0.0]);
        let lab = spawn(list, ctx, foe, b"HackLab", [140.0, 100.0, 0.0]);
        let module = spy_module(list, ctx, center, 7200);
        on_build_complete(list, lab, ctx).unwrap();
        let executed = |list: &ObjectList| {
            list.objects[center].modules[module]
                .upgrade
                .as_ref()
                .expect("an upgrade mux")
                .executed
        };
        assert!(executed(list));

        let class = oxide_hour_logic::module_xfer::module_xfer(b"SpyVisionUpdate")
            .expect("a SpyVisionUpdate xfer");
        let extras = class.extras.expect("SpyVisionUpdate extras");
        let mut save = XferSave::new(Cursor::new(Vec::new()));
        extras(
            &mut save,
            &mut oxide_hour_logic::module_xfer::ModuleXferArgs {
                list: &mut *list,
                ctx: &mut *ctx,
                object: center,
                module,
            },
        )
        .unwrap();
        let bytes = save.into_inner().into_inner();

        list.objects[center].modules[module]
            .upgrade
            .as_mut()
            .expect("an upgrade mux")
            .executed = false;
        let mut load = XferLoad::new(Cursor::new(&bytes[..]));
        extras(
            &mut load,
            &mut oxide_hour_logic::module_xfer::ModuleXferArgs {
                list: &mut *list,
                ctx: &mut *ctx,
                object: center,
                module,
            },
        )
        .unwrap();
        assert!(executed(list));
    });
}

#[test]
fn sabotage_disables_an_active_internet_center_until_the_configured_frame() {
    with_game(|list, ctx, [spy, foe, _other]| {
        let saboteur = spawn(list, ctx, spy, b"GLAInfantrySaboteur", [100.0, 100.0, 0.0]);
        let center = spawn(list, ctx, foe, b"ChinaInternetCenter", [104.0, 100.0, 0.0]);
        let module = spy_module(list, ctx, center, 7200);
        let data = spy_data(list, ctx, center, module);
        // Activate as the upgrade would, with `SelfPoweredDuration`
        // (20000 ms = 600 frames).
        spy_vision::activate(list, ctx, center, module, &data, data.self_powered_duration);
        assert!(spy_state(list, center, module).currently_active);
        assert_eq!(spy_state(list, center, module).deactivate_frame, 700);

        set_ai_goal(list, saboteur, list.objects[center].id);
        partition::update(list, ctx).unwrap();

        let state = spy_state(list, center, module);
        assert!(!state.currently_active, "the sabotage turns vision off");
        // The direct disable loop uses now + SabotageDuration, but the
        // target's own disabled edge (`onDisabledEdge(true)`) then sets an
        // essentially permanent disable and sleeps it forever, exactly as
        // `Object::setDisabledUntil` does.
        assert_eq!(state.disabled_until_frame, u32::MAX);
        assert!(state.reset_timers_next_update);
        assert_eq!(
            list.objects[center].modules[module]
                .update
                .expect("an update module")
                .next_call_frame(),
            UPDATE_SLEEP_FOREVER,
            "the disabled edge sleeps the module"
        );
        assert_eq!(
            list.objects[center].disabled_till_frame[1],
            100 + SABOTAGE_FRAMES,
            "DISABLED_HACKED still expires at the configured frame"
        );
        assert_ne!(
            list.objects[center].disabled_mask & (1 << 1),
            0,
            "DISABLED_HACKED is set on the center"
        );

        // When the object's own disabledness clears, `onDisabledEdge(false)`
        // wakes the module; the reset then waits a self-powered interval.
        ctx.frame = 100 + SABOTAGE_FRAMES;
        frame::check_disabled_status(list, ctx).unwrap();
        assert_eq!(list.objects[center].disabled_mask, 0);
        assert_eq!(
            list.objects[center].modules[module]
                .update
                .expect("an update module")
                .next_call_frame(),
            ctx.frame + 1
        );
        ctx.frame += 1;
        assert_eq!(
            spy_vision::update(list, ctx, center, module, &data),
            7200,
            "the first update after the disable waits the interval"
        );
        assert!(!spy_state(list, center, module).currently_active);
    });
}

#[test]
fn a_self_powered_internet_center_waits_its_interval_then_reactivates() {
    with_game(|list, ctx, [_spy, foe, _other]| {
        let center = spawn(list, ctx, foe, b"ChinaInternetCenter", [100.0, 100.0, 0.0]);
        let module = spy_module(list, ctx, center, 7200);
        let data = spy_data(list, ctx, center, module);
        assert!(!spy_state(list, center, module).currently_active);

        // A disable ends at frame 550 (100 + 450): the reset runs first and
        // waits a whole `SelfPoweredInterval` (240000 ms = 7200 frames).
        state_mut(list, center, module).reset_timers_next_update = true;
        state_mut(list, center, module).disabled_until_frame = 550;
        ctx.frame = 550;
        assert_eq!(spy_vision::update(list, ctx, center, module, &data), 7200);
        assert!(!spy_state(list, center, module).currently_active);
        assert!(!spy_state(list, center, module).reset_timers_next_update);

        // The next wake turns it on for `SelfPoweredDuration` (600 frames).
        ctx.frame = 550 + 7200;
        assert_eq!(spy_vision::update(list, ctx, center, module, &data), 600);
        let state = spy_state(list, center, module);
        assert!(state.currently_active);
        assert_eq!(state.deactivate_frame, 550 + 7200 + 600);
    });
}

#[test]
fn capture_flicks_the_active_switch_from_the_old_owner_to_the_new_one() {
    with_game(|list, ctx, [spy, foe, _other]| {
        let source = spawn(list, ctx, spy, b"SpyTower", [40.0, 40.0, 0.0]);
        let minion = spawn(list, ctx, spy, b"SpyMinion", [180.0, 40.0, 0.0]);
        let enemy = spawn(list, ctx, foe, b"FoeTower", [180.0, 160.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_special_power(list, ctx, source, b"SpyPower").unwrap();
        assert_ne!(
            shroud_at(list, list.objects[minion].position, foe),
            CellShroudStatus::Clear,
            "the foe does not see the spy's minion before capture"
        );

        let new_team = ctx.players.players[foe].default_team.unwrap();
        set_team(list, ctx, source, new_team).unwrap();

        let module = spy_module(list, ctx, source, 0);
        let state = spy_state(list, source, module);
        assert!(state.currently_active, "capture keeps the switch on");
        assert_eq!(state.deactivate_frame, 190, "the timer is unchanged");
        assert_eq!(
            shroud_at(list, list.objects[minion].position, foe),
            CellShroudStatus::Clear,
            "the new owner now spies on its enemies"
        );

        // The old owner's reveal is a queued unlook (30 frames), not an
        // immediate removal.
        ctx.frame = 100 + 29;
        partition::update(list, ctx).unwrap();
        assert_eq!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear
        );
        ctx.frame = 100 + 31;
        partition::update(list, ctx).unwrap();
        assert_ne!(
            shroud_at(list, list.objects[enemy].position, spy),
            CellShroudStatus::Clear
        );
    });
}

fn state_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut spy_vision::SpyVision {
    match &mut list.objects[object].modules[module].state {
        ModuleState::SpyVision(state) => state,
        _ => panic!("a SpyVisionUpdate"),
    }
}
