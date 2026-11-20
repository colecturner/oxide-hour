// `SPECIAL_POWER` command buttons outside a script: `Object::doCommandButton`
// and `Object::doCommandButtonAtPosition` pass the button's power to
// `Object::doSpecialPower`/`doSpecialPowerAtLocation`, which ask
// `SpecialPowerStore::canUseSpecialPower` unless a script forces it. The OCL
// power is the already-ported one; these tests use its retail names and
// values through real INI, object creation and frame updates.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::{do_command_button, do_command_button_at_position};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SCIENCE_EmergencyRepair3
End
SpecialPower SuperweaponEmergencyRepair
  ReloadTime = 240000
End
SpecialPower SuperweaponEmergencyRepairLocked
  ReloadTime = 240000
  RequiredScience = SCIENCE_EmergencyRepair3
End
ObjectCreationList SUPERWEAPON_RepairVehicles1
  CreateObject
    ObjectNames = RepairVehiclesInArea_InvisibleMarker_Level1
  End
End
Object RepairVehiclesInArea_InvisibleMarker_Level1
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
CommandButton Command_EmergencyRepair
  Command = SPECIAL_POWER
  SpecialPower = SuperweaponEmergencyRepair
End
CommandButton Command_EmergencyRepairLocked
  Command = SPECIAL_POWER
  SpecialPower = SuperweaponEmergencyRepairLocked
End
CommandSet EmergencyRepairSet
  1 = Command_EmergencyRepair
  2 = Command_EmergencyRepairLocked
End
Object EmergencyRepair
  KindOf = STRUCTURE IMMOBILE
  CommandSet = EmergencyRepairSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairFarthest
  KindOf = STRUCTURE IMMOBILE
  CommandSet = EmergencyRepairSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_EDGE_FARTHEST_FROM_TARGET
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairPaused
  KindOf = STRUCTURE IMMOBILE
  CommandSet = EmergencyRepairSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_LOCATION
    StartsPaused = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairLocked
  KindOf = STRUCTURE IMMOBILE
  CommandSet = EmergencyRepairSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepairLocked
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// A two-player game on a 200 by 200 map.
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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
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
    f(&mut list, &mut ctx, human);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn advance_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        update_objects(list, ctx).unwrap();
    }
    assert_eq!(ctx.frame, frame);
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

fn available_on_frame(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
            _ => None,
        })
        .expect("a SpecialPowerModule")
}

fn paused_count(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer.paused_count),
            _ => None,
        })
        .expect("a SpecialPowerModule")
}

fn created_name(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Vec<u8> {
    ctx.things.templates[list.objects[object].template]
        .name
        .clone()
}

fn last_created(list: &ObjectList) -> usize {
    list.objects.len() - 1
}

#[test]
fn a_player_location_button_creates_at_the_module_s_create_location_and_recharges() {
    with_game(|list, ctx, player| {
        let source = spawn(list, ctx, player, b"EmergencyRepair", [150.0, 150.0, 0.0]);
        advance_to(list, ctx, 100);
        assert_eq!(available_on_frame(list, source), 7200);

        do_command_button_at_position(
            list,
            ctx,
            source,
            button(ctx, b"Command_EmergencyRepair"),
            [10.0, 10.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();

        let made = last_created(list);
        assert_eq!(
            created_name(list, ctx, made),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(list.objects[made].position, [10.0, 10.0, 0.0]);
        assert_eq!(available_on_frame(list, source), 100 + 7200);
    });
}

#[test]
fn an_ai_no_target_button_creates_at_the_source_and_ignores_create_location() {
    with_game(|list, ctx, player| {
        let source = spawn(
            list,
            ctx,
            player,
            b"EmergencyRepairFarthest",
            [100.0, 200.0, 0.0],
        );
        advance_to(list, ctx, 100);

        do_command_button(
            list,
            ctx,
            source,
            button(ctx, b"Command_EmergencyRepair"),
            CommandSource::Ai,
        )
        .unwrap();

        // `OCLSpecialPower::doSpecialPower` creates at its own position and
        // does not consult `CreateLocation` (here the farthest map corner).
        let made = last_created(list);
        assert_eq!(
            created_name(list, ctx, made),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(list.objects[made].position, [100.0, 200.0, 0.0]);
        assert_eq!(available_on_frame(list, source), 100 + 7200);
    });
}

#[test]
fn a_missing_required_science_stops_a_player_button_but_not_a_script() {
    with_game(|list, ctx, player| {
        let source = spawn(
            list,
            ctx,
            player,
            b"EmergencyRepairLocked",
            [50.0, 50.0, 0.0],
        );
        advance_to(list, ctx, 100);
        let count = list.objects.len();
        assert_eq!(available_on_frame(list, source), 7200);

        // `canUseSpecialPower` still finds the module but the controlling
        // player lacks `RequiredScience`: nothing happens, including the
        // recharge.
        do_command_button(
            list,
            ctx,
            source,
            button(ctx, b"Command_EmergencyRepairLocked"),
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(list.objects.len(), count);
        assert_eq!(available_on_frame(list, source), 7200);

        // A script forces the power regardless of the science.
        do_command_button(
            list,
            ctx,
            source,
            button(ctx, b"Command_EmergencyRepairLocked"),
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(
            created_name(list, ctx, last_created(list)),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(available_on_frame(list, source), 100 + 7200);

        // With the science the player's button passes the same gate.
        let science = ctx.name_keys.name_to_key(b"SCIENCE_EmergencyRepair3");
        ctx.players.players[player].sciences.push(science);
        advance_to(list, ctx, 200);
        do_command_button(
            list,
            ctx,
            source,
            button(ctx, b"Command_EmergencyRepairLocked"),
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(
            created_name(list, ctx, last_created(list)),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(available_on_frame(list, source), 200 + 7200);
    });
}

#[test]
fn a_player_button_on_a_paused_ocl_power_still_creates_its_list() {
    with_game(|list, ctx, player| {
        let source = spawn(
            list,
            ctx,
            player,
            b"EmergencyRepairPaused",
            [150.0, 150.0, 0.0],
        );
        advance_to(list, ctx, 100);
        assert_eq!(paused_count(list, source), 1);
        assert_eq!(available_on_frame(list, source), 7200);

        do_command_button_at_position(
            list,
            ctx,
            source,
            button(ctx, b"Command_EmergencyRepair"),
            [10.0, 10.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();

        // `SpecialPowerModule::doSpecialPowerAtLocation` returns while
        // paused, but `OCLSpecialPower` still creates its list.
        let made = last_created(list);
        assert_eq!(
            created_name(list, ctx, made),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(list.objects[made].position, [10.0, 10.0, 0.0]);
        assert_eq!(available_on_frame(list, source), 7200);
    });
}

#[test]
fn a_player_button_for_a_power_the_object_lacks_does_nothing() {
    with_game(|list, ctx, player| {
        let source = spawn(list, ctx, player, b"EmergencyRepair", [150.0, 150.0, 0.0]);
        advance_to(list, ctx, 100);
        let count = list.objects.len();

        // The button names a power whose module this object does not have:
        // `getSpecialPowerModule` finds nothing and the button stops there.
        do_command_button(
            list,
            ctx,
            source,
            button(ctx, b"Command_EmergencyRepairLocked"),
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(list.objects.len(), count);
        assert_eq!(available_on_frame(list, source), 7200);
    });
}
