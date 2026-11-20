// The computer players' AIPlayer: their build lists and timers.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{DozerAction, DozerPrimary, ModuleState};
use oxide_hour_logic::object::{
    new_object, NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{AiKind, NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SideInfo America
    ResourceGatherersNormal = 3
  End
End
Object Depot
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object HoleDepot
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = RebuildHoleExposeDie ModuleTag_Hole
    HoleName = DepotHole
    HoleMaxHealth = 50.0
  End
  Behavior = DestroyDie ModuleTag_Destroy
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DepotHole
  KindOf = STRUCTURE IMMOBILE REBUILD_HOLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = RebuildHoleBehavior ModuleTag_Rebuild
    WorkerObjectName = Dozer
    WorkerRespawnDelay = 100000
  End
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:20 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
End
Object Dozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
End
Upgrade Upgrade_Better
  Type = PLAYER
  BuildTime = 0.1
  BuildCost = 100
End
Upgrade Upgrade_Armor
  Type = OBJECT
  BuildTime = 0.1
  BuildCost = 50
End
Object Lab
  KindOf = STRUCTURE IMMOBILE
  CommandSet = LabSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 9
  End
  Behavior = ArmorUpgrade ModuleTag_Armor
    TriggeredBy = Upgrade_Armor
  End
End
Upgrade Upgrade_Speed
  Type = PLAYER
  BuildTime = 0.1
  BuildCost = 10
End
CommandButton Command_Speed
  Command = PLAYER_UPGRADE
  Upgrade = Upgrade_Speed
End
CommandButton Command_Better
  Command = PLAYER_UPGRADE
  Upgrade = Upgrade_Better
End
CommandButton Command_Armor
  Command = OBJECT_UPGRADE
  Upgrade = Upgrade_Armor
End
CommandSet LabSet
  1 = Command_Better
  2 = Command_Armor
  3 = Command_Speed
End
CommandButton Command_Dozer
  Command = UNIT_BUILD
  Object = Dozer
End
CommandSet BarracksSet
  1 = Command_Dozer
End
Object Stash
  KindOf = STRUCTURE SUPPLY_SOURCE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 2
  End
End
Object Refinery
  KindOf = STRUCTURE CASH_GENERATOR IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
End
Object Raider
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
End
";

fn build_entry(name: &[u8], location: [f32; 3], initially: bool) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: initially,
        num_rebuilds: 1,
        health: 50,
        ..BuildListInfo::default()
    }
}

/// A three-player game with a computer build list, its initially built
/// entries on the map, and nothing else.
fn with_hole_ai_game<F>(build_list: Vec<BuildListInfo>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    sides.sides[2].build_list = build_list;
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
    f(&mut list, &mut ctx, computer);
}

#[test]
fn upgrade_buttons_research_at_a_price_and_complete_for_the_player_or_object() {
    use oxide_hour_logic::ai_player::build_upgrade;
    use oxide_hour_logic::command_button::do_command_button;
    use oxide_hour_logic::module::CommandSource;
    use oxide_hour_logic::production::{cancel_and_refund_all_production, production};
    use oxide_hour_logic::script_engine::ScriptEngine;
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer].default_team;

    let mut list = ObjectList::default();
    list.scripts = Some(Box::new(ScriptEngine::default()));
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
    let lab_type = data.things.find_index(b"Lab").unwrap();
    let lab = new_object(&mut list, &mut ctx, lab_type, team, 0).unwrap();
    new_map(&mut list, &mut ctx).unwrap();
    ctx.players.players[computer].energy_production = 1;
    ctx.players.players[computer].money = 200;
    let button = |ctx: &NewObjectContext<'_>, name: &[u8]| ctx.commands.find_button(name).unwrap();
    let mask = |ctx: &NewObjectContext<'_>, name: &[u8]| {
        let upgrade = ctx
            .upgrades
            .templates
            .iter()
            .find(|u| u.name == name)
            .unwrap();
        oxide_hour_logic::upgrade::template_mask(upgrade)
    };
    let run = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        for _ in 0..4 {
            ctx.frame += 1;
            update_objects(list, ctx).unwrap();
        }
    };

    // A disabled lab does nothing; then the player pays once, however many
    // times the button is pressed, and the computer's own request is refused.
    let better = button(&ctx, b"Command_Better");
    list.objects[lab].disabled_mask = 1;
    do_command_button(&mut list, &mut ctx, lab, better, CommandSource::Script).unwrap();
    assert_eq!(ctx.players.players[computer].money, 200);
    list.objects[lab].disabled_mask = 0;
    for _ in 0..2 {
        do_command_button(&mut list, &mut ctx, lab, better, CommandSource::Script).unwrap();
    }
    build_upgrade(&mut list, &mut ctx, computer, b"Upgrade_Better").unwrap();
    assert_eq!(ctx.players.players[computer].money, 100);
    let better_mask = mask(&ctx, b"Upgrade_Better");
    assert_eq!(
        ctx.players.players[computer].upgrades_in_progress,
        better_mask
    );
    assert_eq!(production(&list, &ctx, lab).unwrap().queue.len(), 1);
    run(&mut list, &mut ctx);
    let p = &ctx.players.players[computer];
    assert_eq!(p.upgrades_completed, better_mask);
    assert_eq!(p.upgrades_in_progress, 0);
    assert!(production(&list, &ctx, lab).unwrap().queue.is_empty());
    let id = list.objects[lab].id;
    assert_eq!(
        list.scripts.as_ref().unwrap().completed_upgrades,
        [(computer, b"Upgrade_Better".to_vec(), id)]
    );
    // A second research of what the player has is refused.
    do_command_button(&mut list, &mut ctx, lab, better, CommandSource::Script).unwrap();
    assert_eq!(ctx.players.players[computer].money, 100);

    // An object upgrade comes to the lab and is not bought twice.
    let armor = button(&ctx, b"Command_Armor");
    do_command_button(&mut list, &mut ctx, lab, armor, CommandSource::Script).unwrap();
    assert_eq!(ctx.players.players[computer].money, 50);
    run(&mut list, &mut ctx);
    assert_eq!(
        list.objects[lab].upgrades_completed,
        mask(&ctx, b"Upgrade_Armor")
    );
    assert_eq!(
        ctx.players.players[computer].upgrades_completed,
        better_mask
    );
    do_command_button(&mut list, &mut ctx, lab, armor, CommandSource::Script).unwrap();
    assert_eq!(ctx.players.players[computer].money, 50);

    // A computer finds the factory of its build list; cancelling repays it
    // and the upgrade is no longer in production.
    build_upgrade(&mut list, &mut ctx, computer, b"Upgrade_Speed").unwrap();
    assert_eq!(ctx.players.players[computer].money, 40);
    // The original also leaves an object upgrade marked in production.
    let armor_mask = mask(&ctx, b"Upgrade_Armor");
    assert_eq!(
        ctx.players.players[computer].upgrades_in_progress,
        mask(&ctx, b"Upgrade_Speed") | armor_mask
    );
    let module = oxide_hour_logic::production::production_module(&list, &ctx, lab).unwrap();
    cancel_and_refund_all_production(&mut list, &mut ctx, lab, module);
    assert_eq!(ctx.players.players[computer].money, 50);
    assert_eq!(
        ctx.players.players[computer].upgrades_in_progress,
        armor_mask
    );
    assert!(production(&list, &ctx, lab).unwrap().queue.is_empty());
}

#[test]
fn a_computer_player_builds_a_team_and_activates_it_when_done() {
    use oxide_hour_logic::ai_team::build_specific_ai_team;
    use oxide_hour_logic::team::CreateUnitsInfo;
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer].default_team;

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
    let barracks = data.things.find_index(b"Barracks").unwrap();
    let factory = new_object(&mut list, &mut ctx, barracks, team, 0).unwrap();
    new_map(&mut list, &mut ctx).unwrap();
    list.objects[factory].command_set_override = b"BarracksSet".to_vec();
    let team = team.unwrap();
    let proto = ctx.teams.teams[team].prototype;
    ctx.teams.prototypes[proto].template.units_info = vec![
        CreateUnitsInfo {
            min_units: 1,
            max_units: 2,
            unit_thing_name: b"Dozer".to_vec(),
        },
        CreateUnitsInfo {
            min_units: 1,
            max_units: 1,
            unit_thing_name: b"Nothing".to_vec(),
        },
    ];
    ctx.teams.teams[team].active = false;
    ctx.players.players[computer].can_build_units = true;
    ctx.players.players[computer].energy_production = 1;
    ctx.players.players[computer].money = 300;
    // Too little money for the average team still queues; units disabled do not.
    ctx.players.players[computer].can_build_units = false;
    build_specific_ai_team(&mut list, &mut ctx, computer, proto, false).unwrap();
    let queued = |ctx: &NewObjectContext<'_>| {
        ctx.players.players[computer]
            .ai
            .as_ref()
            .unwrap()
            .team_build_queue
            .clone()
    };
    assert!(queued(&ctx).is_empty());
    ctx.players.players[computer].can_build_units = true;
    build_specific_ai_team(&mut list, &mut ctx, computer, proto, false).unwrap();
    let orders = queued(&ctx)[0].work_orders.clone();
    // The required come first, each order for what the team's list named.
    assert_eq!(orders.len(), 2);
    assert_eq!((orders[0].required, orders[0].num_required), (true, 1));
    assert_eq!((orders[1].required, orders[1].num_required), (false, 1));
    assert!(!ctx.teams.teams[team].active);
    // The money buys the first, and the second waits; the team is ready once
    // its work is done, and starts when the money for the other comes in.
    let mut active_at = None;
    for frame in 1..600 {
        ctx.frame = frame;
        update_objects(&mut list, &mut ctx).unwrap();
        if frame == 200 {
            assert!(!ctx.teams.teams[team].active);
            assert_eq!(queued(&ctx)[0].work_orders[0].num_completed, 1);
            ctx.players.players[computer].money = 300;
        }
        if ctx.teams.teams[team].active {
            active_at = Some(frame);
            break;
        }
    }
    assert!(active_at.is_some());
    assert!(queued(&ctx).is_empty());
    let dozer = data.things.find_index(b"Dozer").unwrap();
    let built = ctx.teams.teams[team]
        .members
        .iter()
        .filter(|&&m| list.objects[m].template == dozer)
        .count();
    assert_eq!(built, 2);
}

#[test]
fn a_computer_player_builds_its_list_then_runs_its_timers() {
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
    sides.sides[2].build_list = vec![
        build_entry(b"Depot", [100.0, 0.0, 0.0], true),
        build_entry(b"Depot", [300.0, 0.0, 0.0], false),
        build_entry(b"Missing", [900.0, 0.0, 0.0], true),
    ];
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let ai = players.players[computer].ai.as_ref().unwrap();
    assert_eq!(ai.kind, AiKind::Campaign);
    assert_eq!((ai.team_timer, ai.structure_timer), (2, 2));
    // A campaign AI's production starts off.
    assert!(!players.players[computer].can_build_units);
    let team = players.players[computer].default_team;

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
    let barracks = data.things.find_index(b"Barracks").unwrap();
    let factory = new_object(&mut list, &mut ctx, barracks, team, 0).unwrap();
    let factory_id = list.objects[factory].id;
    new_map(&mut list, &mut ctx).unwrap();

    let p = &ctx.players.players[computer];
    // The factory leads the list, unbuildable; the first entry is built,
    // the second gains a rebuild, and the one with no template stays.
    assert_eq!(p.build_list.len(), 4);
    assert_eq!(p.build_list[0].object_id, factory_id);
    assert_eq!(p.build_list[0].num_rebuilds, 0);
    let depot = &p.build_list[1];
    assert_eq!(depot.object_timestamp, 1);
    assert_eq!(
        (depot.is_supply_building, depot.current_gatherers),
        (true, -1)
    );
    assert_eq!(depot.desired_gatherers, 4);
    assert_eq!(depot.num_rebuilds, 1);
    assert_eq!(p.build_list[2].num_rebuilds, 2);
    assert_eq!(p.build_list[2].object_id, 0);
    assert_eq!(p.build_list[3].object_id, 0);
    // The structure is finished, where the entry put it, with its name
    // and health, on the player's default team.
    let built = list.find(depot.object_id).expect("the built structure");
    let o = &list.objects[built];
    assert_eq!(o.status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
    assert_eq!(o.position, [100.0, 0.0, 0.0]);
    assert_eq!(o.name, b"AiBuilding");
    assert_eq!(Some(o.team), team);
    // The base center takes in the factory, at the origin, and the two
    // entries with templates.
    let ai = p.ai.as_ref().unwrap();
    assert!(ai.base_center_set);
    assert_eq!(ai.base_center, [400.0 / 3.0, 0.0]);
    // The structure restarted the AI's delays.
    assert_eq!((ai.build_delay, ai.team_delay), (0, 0));

    // Frame 0: the structure timer runs; not ready, it waits two seconds.
    update_objects(&mut list, &mut ctx).unwrap();
    let ai = ctx.players.players[computer].ai.as_ref().unwrap();
    assert_eq!((ai.structure_timer, ai.build_delay), (1, 60));
    assert!(!ai.ready_to_build_structure);
    // Frame 1: ready. The second entry wants a dozer, and there is none
    // nor a command set to make one with, so its delay starts over.
    update_objects(&mut list, &mut ctx).unwrap();
    let ai = ctx.players.players[computer].ai.as_ref().unwrap();
    assert_eq!((ai.structure_timer, ai.build_delay), (0, 60));
    assert!(ai.ready_to_build_structure);
    assert_eq!(ctx.players.players[computer].build_list[2].object_id, 0);
    assert_eq!(ctx.frame, 2);

    // With a command set and the money, the next try queues a dozer at
    // the head of the team queue, for the default team, once only.
    list.objects[factory].command_set_override = b"BarracksSet".to_vec();
    ctx.players.players[computer].money = 1_000;
    ctx.players.players[computer]
        .ai
        .as_mut()
        .unwrap()
        .build_delay = 0;
    update_objects(&mut list, &mut ctx).unwrap();
    let p = &ctx.players.players[computer];
    assert_eq!(p.money, 700);
    let ai = p.ai.as_ref().unwrap();
    assert_eq!(ai.team_build_queue.len(), 1);
    let queued = &ai.team_build_queue[0];
    assert_eq!(Some(queued.team), team);
    assert!(queued.priority_build);
    assert_eq!(queued.frame_started, 2);
    let dozer = data.things.find_index(b"Dozer").unwrap();
    let order = queued.work_orders[0];
    assert_eq!((order.thing, order.factory), (dozer, factory_id));
    assert_eq!(order.num_required, 1);
    let queue = |list: &ObjectList| {
        list.objects[factory]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Production(production) => Some(production.clone()),
                _ => None,
            })
            .expect("a production queue")
    };
    let production = queue(&list);
    assert_eq!(production.unique_id, 2);
    assert_eq!(production.queue.len(), 1);
    assert_eq!(production.queue[0].production_id, 1);
    assert_eq!(production.queue[0].quantity_total, 1);
    assert_eq!(production.count_unit_type_in_queue(dozer), 1);
    // A dozer's three frames count down, then it leaves by the exit, the
    // factory its producer, and the queue is empty.
    ctx.players.players[computer].energy_production = 1;
    ctx.players.players[computer]
        .ai
        .as_mut()
        .unwrap()
        .build_delay = 0;
    let made = list.objects.len();
    for _ in 0..2 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(queue(&list).queue[0].frames_under_construction, 2);
    assert_eq!(list.objects.len(), made);
    update_objects(&mut list, &mut ctx).unwrap();
    assert!(queue(&list).queue.is_empty());
    let built = &list.objects[made];
    assert_eq!(built.template, dozer);
    assert_eq!(built.producer, factory_id);
    assert_eq!(built.position, [10.0, 20.0, 0.0]);
    let p = &ctx.players.players[computer];
    assert_eq!(p.money, 700);
    // Its order is done, and with it the default team's entry in the queue.
    assert!(p.ai.as_ref().unwrap().team_build_queue.is_empty());
}

const DOZER_OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor DozerLocomotor
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = FOUR_WHEELS
End
Object Depot
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 100
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER VEHICLE
  CommandSet = DozerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    BoredTime = 100000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL DozerLocomotor
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
CommandButton Command_Depot
  Command = DOZER_CONSTRUCT
  Object = Depot
End
CommandSet DozerSet
  1 = Command_Depot
End
";

#[test]
fn a_computer_players_dozer_starts_its_structure_on_flattened_ground() {
    use oxide_hour_logic::object::set_position;
    use oxide_hour_logic::partition;
    use oxide_hour_logic::terrain::Terrain;
    use oxide_hour_map::height_map::WorldHeightMap;
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(DOZER_OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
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
    sides.sides[2].build_list = vec![build_entry(b"Depot", [100.0, 100.0, 0.0], false)];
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer].default_team;
    players.players[computer].money = 1_000;
    // Level ground at 10, but for a bump under the site's center.
    let mut heights = vec![16; 41 * 41];
    heights[10 * 41 + 10] = 32;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: heights,
        boundaries: vec![(40, 40)],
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let template = data.things.find_index(b"Dozer").unwrap();
    let dozer = new_object(&mut list, &mut ctx, template, team, 0).unwrap();
    set_position(&mut list, &ctx, dozer, [200.0, 200.0, 10.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    new_map(&mut list, &mut ctx).unwrap();

    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();

    let p = &ctx.players.players[computer];
    assert_eq!(p.money, 900);
    let info = p
        .build_list
        .iter()
        .find(|info| info.template_name == b"Depot")
        .unwrap();
    assert!(info.under_construction);
    // Not initially built, it gained a rebuild, and this used one.
    assert_eq!(info.num_rebuilds, 1);
    assert_eq!(info.object_timestamp, 2);
    let ai = p.ai.as_ref().unwrap();
    assert!(!ai.ready_to_build_structure);
    assert_eq!(ai.structure_timer, 300);
    let made = list.find(info.object_id).unwrap();
    let o = &list.objects[made];
    let dozer_id = list.objects[dozer].id;
    assert_eq!((o.producer, o.builder), (dozer_id, dozer_id));
    assert_ne!(o.status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
    assert_eq!(o.construction_percent, 0.0);
    assert_eq!(oxide_hour_logic::body::health(o), 1.0);
    // The average under the site, 10.67, rounds to raw height 17, which
    // the bump levels down to.
    assert_eq!(o.position, [100.0, 100.0, 17.0 * 0.625]);
    assert_eq!(terrain.ground_height(100.0, 100.0), 17.0 * 0.625);
    let task = list.objects[dozer]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(ai) => ai.dozer.as_ref()?.build_task.clone(),
            _ => None,
        })
        .expect("a build task");
    assert_eq!(task.target, info.object_id);
    assert_eq!(task.order_frame, 1);
    assert_eq!(task.dock_start, task.dock_action);
    // It ends five cells farther from the site.
    let dx = task.dock_end[0] - task.dock_action[0];
    let dy = task.dock_end[1] - task.dock_action[1];
    assert!(((dx * dx + dy * dy).sqrt() - 50.0).abs() < 0.001);
    let module = pathfind::ai_module(&list, dozer).unwrap();
    let primary = |list: &ObjectList| match &list.objects[dozer].modules[module].state {
        ModuleState::Ai(ai) => ai.dozer.as_ref().unwrap().clone(),
        _ => unreachable!(),
    };
    assert_eq!(
        primary(&list).primary,
        DozerPrimary::Build(DozerAction::PickActionPos)
    );

    // It drives to the site and works there, the structure gaining a
    // share of its percent and health a frame for its 30 frames.
    ctx.players.players[computer].energy_production = 1;
    let mut percent = 0.0f32;
    let mut frames_working = 0;
    let site = list.find(task.target).unwrap();
    for _ in 0..2000 {
        update_objects(&mut list, &mut ctx).unwrap();
        let o = &list.objects[site];
        if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
            break;
        }
        if o.construction_percent != percent {
            assert_eq!(
                primary(&list).primary,
                DozerPrimary::Build(DozerAction::BuildAtDock)
            );
            frames_working += 1;
            percent = o.construction_percent;
        }
    }
    let o = &list.objects[site];
    assert_eq!(
        o.status & OBJECT_STATUS_UNDER_CONSTRUCTION,
        0,
        "never finished"
    );
    assert_eq!(frames_working, 29);
    assert_eq!(o.construction_percent, -1.0);
    // The list's entry then gives it its 50 percent of the initial health.
    assert_eq!(oxide_hour_logic::body::health(o), 100.0);

    // Its task is done, the list knows, and it moves off to its end point.
    let d = primary(&list);
    assert_eq!(d.primary, DozerPrimary::Idle);
    assert_eq!(d.build_task, None);
    let info = ctx.players.players[computer]
        .build_list
        .iter()
        .find(|info| info.template_name == b"Depot")
        .unwrap();
    assert!(!info.under_construction);
    let ai = ctx.players.players[computer].ai.as_ref().unwrap();
    assert_eq!(ai.team_delay, 0);
    let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
        unreachable!();
    };
    assert!(!state.is_idle());
    let goal = state.machine.as_ref().unwrap().goal_position;
    assert!(((goal[0] - task.dock_end[0]).abs() + (goal[1] - task.dock_end[1]).abs()) < 30.0);
}

#[test]
fn power_counts_finished_producers_and_consumers_and_browns_out() {
    use oxide_hour_logic::energy::adjust_power;
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(POWER_OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Power"] {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"playerName"),
            DictValue::AsciiString(name.into()),
        );
        dict.set(
            keys.name_to_key(b"playerFaction"),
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
    let team = players.players[1].default_team;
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
    let thing = |name: &[u8]| data.things.find_index(name).unwrap();
    let plant = new_object(&mut list, &mut ctx, thing(b"Plant"), team, 0).unwrap();
    assert_eq!(ctx.players.players[1].energy_production, 5);
    // A consumer under construction does not count.
    let building = 1 << 3;
    new_object(&mut list, &mut ctx, thing(b"Fence"), team, building).unwrap();
    assert_eq!(ctx.players.players[1].energy_consumption, 0);
    let fence = new_object(&mut list, &mut ctx, thing(b"Fence"), team, 0).unwrap();
    assert_eq!(ctx.players.players[1].energy_consumption, 3);
    assert_eq!(ctx.players.players[1].energy_supply_ratio(), 5.0 / 3.0);
    assert_eq!(list.objects[fence].disabled_mask, 0);
    // Short of power, its powered objects are disabled and the radar off,
    // until the power comes back.
    adjust_power(&mut list, &mut ctx, 1, -4, true);
    assert!(ctx.players.players[1].radar_disabled);
    assert_eq!(list.objects[fence].disabled_mask, 1 << 6);
    assert_eq!(list.objects[plant].disabled_mask, 0);
    adjust_power(&mut list, &mut ctx, 1, 2, true);
    assert!(!ctx.players.players[1].radar_disabled);
    assert_eq!(list.objects[fence].disabled_mask, 0);
}

const POWER_OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Plant
  KindOf = STRUCTURE
  EnergyProduction = 5
End
Object Fence
  KindOf = STRUCTURE POWERED
  EnergyProduction = -3
End
";

const SKILL_OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SCIENCE_First
  SciencePurchasePointCost = 1
End
Science SCIENCE_Second
  PrerequisiteSciences = SCIENCE_First
  SciencePurchasePointCost = 1
End
Science SCIENCE_Dear
  SciencePurchasePointCost = 5
End
AIData
  SideInfo America
    SkillSet1
      Science = SCIENCE_Second
      Science = SCIENCE_First
      Science = SCIENCE_Dear
    End
  End
End
SpecialPower SpecialShared
  Enum = SPECIAL_DAISY_CUTTER
  ReloadTime = 100000
  SharedSyncedTimer = Yes
  RequiredScience = SCIENCE_First
End
Object Center
  KindOf = STRUCTURE IMMOBILE
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SpecialShared
  End
End
";

#[test]
fn a_computer_player_buys_the_sciences_of_its_skill_set_and_they_wake_its_powers() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(SKILL_OBJECTS.as_bytes(), LoadType::Overwrite, None)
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer].default_team;
    players.players[computer].science_purchase_points = 2;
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
    let template = data.things.find_index(b"Center").unwrap();
    let center = new_object(&mut list, &mut ctx, template, team, 0).unwrap();
    new_map(&mut list, &mut ctx).unwrap();
    let timer = |list: &ObjectList| {
        list.objects[center]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::SpecialPower(timer) => Some(timer.clone()),
                _ => None,
            })
            .expect("a special power module")
    };

    // Nothing is bought on frames 0 and 1.
    update_objects(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.frame, 2);
    assert!(ctx.players.players[computer].sciences.is_empty());
    assert_eq!(ctx.players.players[computer].science_purchase_points, 2);

    // On frame 2 the set is read in order: the second science lacks its
    // prerequisite, the first is bought, and the last is too dear, so a
    // point stays. The next frame buys the second.
    update_objects(&mut list, &mut ctx).unwrap();
    let (first, second) = (
        data.sciences.sciences[0].science,
        data.sciences.sciences[1].science,
    );
    assert_eq!(ctx.players.players[computer].sciences, [first]);
    assert_eq!(ctx.players.players[computer].science_purchase_points, 1);
    assert_eq!(
        ctx.players.players[computer]
            .ai
            .as_ref()
            .unwrap()
            .skillset_selector,
        Some(0)
    );
    // The power that needs it is ready now, on its shared timer.
    assert_eq!(timer(&list).available_on_frame, 2);
    assert_eq!(
        ctx.players.players[computer].special_power_ready_timers,
        [(b"SpecialShared".to_vec(), 2)]
    );
    update_objects(&mut list, &mut ctx).unwrap();
    assert_eq!(ctx.players.players[computer].sciences, [first, second]);
    assert_eq!(ctx.players.players[computer].science_purchase_points, 0);
}

#[test]
fn a_supply_source_is_safe_unless_a_seen_enemy_that_counts_is_near() {
    use oxide_hour_logic::ai_player::is_supply_source_safe;
    use oxide_hour_logic::object::set_position;
    use oxide_hour_logic::partition;
    use oxide_hour_logic::player::Relationship;
    use oxide_hour_logic::terrain::Terrain;
    use oxide_hour_map::height_map::WorldHeightMap;
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.ai_data.supply_center_safe_radius = 100.0;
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let human = players
        .players
        .iter()
        .position(|p| {
            p.ai.is_none() && p.player_type == oxide_hour_logic::player::PlayerType::Human
        })
        .expect("a human player");
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
    let (own, theirs) = (
        players.players[computer].default_team,
        players.players[human].default_team,
    );
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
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
    let template = |name: &[u8]| data.things.find_index(name).unwrap();

    // A warehouse that does not exist is safe, even for a human.
    assert!(is_supply_source_safe(&list, &ctx, computer, 200).unwrap());
    assert!(is_supply_source_safe(&list, &ctx, human, 200).unwrap());

    // A far stash and a near one; a raider by the near one.
    let near = new_object(&mut list, &mut ctx, template(b"Stash"), own, 0).unwrap();
    let far = new_object(&mut list, &mut ctx, template(b"Stash"), own, 0).unwrap();
    set_position(&mut list, &ctx, near, [50.0, 50.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, far, [500.0, 50.0, 0.0]).unwrap();
    let raider = new_object(&mut list, &mut ctx, template(b"Raider"), theirs, 0).unwrap();
    set_position(&mut list, &ctx, raider, [100.0, 50.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    assert!(!is_supply_source_safe(&list, &ctx, computer, 200).unwrap());
    // Asking for more halves down to what is there...
    assert!(!is_supply_source_safe(&list, &ctx, computer, 1000).unwrap());
    // ...but not past 100.
    assert!(is_supply_source_safe(&list, &ctx, computer, 201).unwrap());
    // A human has no AI to ask.
    assert!(is_supply_source_safe(&list, &ctx, human, 200).unwrap());

    // A raider further off leaves it safe, measured from its edge.
    set_position(&mut list, &ctx, raider, [300.0, 50.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    assert!(is_supply_source_safe(&list, &ctx, computer, 200).unwrap());

    // A dozer does not count, wherever it is.
    let dozer = new_object(&mut list, &mut ctx, template(b"Dozer"), theirs, 0).unwrap();
    set_position(&mut list, &ctx, dozer, [100.0, 50.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    assert!(is_supply_source_safe(&list, &ctx, computer, 200).unwrap());

    // A refinery of the player's own by the near stash sends the question
    // to the far one, with the raider now beside that.
    let refinery = new_object(&mut list, &mut ctx, template(b"Refinery"), own, 0).unwrap();
    set_position(&mut list, &ctx, refinery, [60.0, 50.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, raider, [550.0, 50.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    assert!(!is_supply_source_safe(&list, &ctx, computer, 200).unwrap());
}

#[test]
fn a_computer_player_rebuilds_a_lost_structure_from_its_hole() {
    with_hole_ai_game(
        vec![build_entry(b"HoleDepot", [100.0, 0.0, 0.0], true)],
        |list, ctx, computer| {
            let ai = ctx.players.players[computer].ai.as_ref().unwrap();
            assert_eq!(ai.kind, AiKind::Campaign);
            assert_eq!((ai.team_timer, ai.structure_timer), (2, 2));
            // A campaign AI's production starts off.
            assert!(!ctx.players.players[computer].can_build_units);
            let team = ctx.players.players[computer].default_team;

            let entry = ctx.players.players[computer]
                .build_list
                .iter()
                .position(|e| e.template_name == b"HoleDepot")
                .unwrap();
            let depot = list
                .find(ctx.players.players[computer].build_list[entry].object_id)
                .expect("the depot");
            let depot_id = list.objects[depot].id;
            let info = oxide_hour_logic::body::DamageInfo {
                damage_type: 0,
                death_type: 0,
                source: None,
                amount: 1000.0,
                kill: false,
                status_type: 0,
            };
            oxide_hour_logic::body::attempt_damage(list, ctx, depot, &info).unwrap();
            let hole_template = ctx.things.find_index(b"DepotHole").unwrap();
            let hole = list
                .objects
                .iter()
                .position(|o| o.template == hole_template)
                .expect("a hole");
            let hole_id = list.objects[hole].id;
            // The original scans its object list newest first and keeps the
            // last hole whose spawner is the lost building, so older holes
            // win. Put younger holes with the same spawner ahead of it.
            for _ in 0..2 {
                let decoy = new_object(list, ctx, hole_template, team, 0).unwrap();
                let module = list.objects[decoy]
                    .modules
                    .iter()
                    .position(|m| matches!(m.state, ModuleState::RebuildHole(_)))
                    .unwrap();
                let ModuleState::RebuildHole(state) =
                    &mut list.objects[decoy].modules[module].state
                else {
                    unreachable!("a RebuildHoleBehavior");
                };
                state.spawner_id = depot_id;
            }
            for _ in 0..3 {
                update_objects(list, ctx).unwrap();
            }
            // Once the depot is gone, the entry takes on its hole.
            assert!(list.find(depot_id).is_none());
            let e = &ctx.players.players[computer].build_list[entry];
            assert_eq!(e.object_id, hole_id);
            assert!(e.object_timestamp > 0);
        },
    );
}

#[test]
fn a_computer_player_does_not_take_a_hole_for_a_captured_building() {
    with_hole_ai_game(
        vec![build_entry(b"HoleDepot", [100.0, 0.0, 0.0], true)],
        |list, ctx, computer| {
            let entry = ctx.players.players[computer]
                .build_list
                .iter()
                .position(|e| e.template_name == b"HoleDepot")
                .unwrap();
            let depot = list
                .find(ctx.players.players[computer].build_list[entry].object_id)
                .expect("the depot");
            let depot_id = list.objects[depot].id;
            let hole_template = ctx.things.find_index(b"DepotHole").unwrap();
            let team = ctx.players.players[computer].default_team;
            let hole = new_object(list, ctx, hole_template, team, 0).unwrap();
            let module = list.objects[hole]
                .modules
                .iter()
                .position(|m| matches!(m.state, ModuleState::RebuildHole(_)))
                .unwrap();
            let ModuleState::RebuildHole(state) = &mut list.objects[hole].modules[module].state
            else {
                unreachable!("a RebuildHoleBehavior");
            };
            state.spawner_id = depot_id;
            // Someone else captures the building rather than destroying it.
            let human_team = ctx.players.players[1]
                .default_team
                .expect("the human's default team");
            list.objects[depot].team = human_team;
            for _ in 0..3 {
                update_objects(list, ctx).unwrap();
            }
            // It is gone from the player's hands, but still on the map: the
            // entry waits for the rebuild delay instead of taking the hole.
            assert!(list.find(depot_id).is_some());
            let e = &ctx.players.players[computer].build_list[entry];
            assert_eq!(e.object_id, INVALID_ID);
            assert!(e.object_timestamp > 0);
        },
    );
}
