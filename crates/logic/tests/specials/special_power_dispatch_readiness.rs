// `MSG_DO_SPECIAL_POWER` through `AIGroup::groupDoSpecialPower`, which asks
// `ActionManager::canDoSpecialPower` (checkSourceRequirements true) before
// each member's `doSpecialPower`
// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:2640-2667`,
// `reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/RTS/ActionManager.cpp`).
// A strategy center's CIA intelligence clicked again before it has
// recharged must not activate its spy vision a second time; in
// `!Golden Replay #1` the second click at frame 27994 re-armed vision
// counts that retail leaves alone.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::dispatch::orders;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const MSG_DO_SPECIAL_POWER: i32 = 1040;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower CiaPower
  Enum = SPECIAL_CIA_INTELLIGENCE
  ReloadTime = 3000
End
SpecialPower TargetedPower
  Enum = SPECIAL_SPY_SATELLITE
  ReloadTime = 3000
End
Object CiaTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpyVisionSpecialPower SpyTag_1
    SpecialPowerTemplate = CiaPower
    BaseDuration = 30000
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
Object TargetedTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpyVisionSpecialPower SpyTag_1
    SpecialPowerTemplate = TargetedPower
    BaseDuration = 30000
  End
  Behavior = SpyVisionUpdate SpyTag_2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  ShroudClearingRange = 50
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
";

/// A flat 200 by 200 map with neutral 0, Spy 1 and Foe 2, enemies.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, [usize; 2]),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Spy Player", true), ("Foe Player", false)] {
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
    let owners = [1, 2];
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

/// The player's `MSG_DO_SPECIAL_POWER` naming `source` as the specific
/// source, as a sidebar shortcut sends it.
fn click(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    power: &[u8],
    source: usize,
) {
    let id = ctx.special_powers.find(power).expect("a power").id;
    let mut message = GameMessage::new(MSG_DO_SPECIAL_POWER, player as i32);
    message.append_integer_argument(id as i32);
    message.append_integer_argument(0);
    message.append_object_id_argument(list.objects[source].id);
    assert!(orders::handle(list, ctx, &message, &mut None).unwrap());
}

fn spy_active(list: &ObjectList, object: usize) -> bool {
    list.objects[object]
        .modules
        .iter()
        .any(|m| matches!(&m.state, ModuleState::SpyVision(state) if state.currently_active))
}

#[test]
fn a_no_target_power_waits_for_its_recharge_before_a_click_uses_it() {
    with_game(|list, ctx, [spy, foe]| {
        // Made at frame 100, the 3000 ms (90 frame) reload ends at 190.
        let source = spawn(list, ctx, spy, b"CiaTower", [40.0, 40.0, 0.0]);
        let enemy = spawn(list, ctx, foe, b"FoeTower", [180.0, 160.0, 0.0]);

        click(list, ctx, spy, b"CiaPower", source);
        assert!(!spy_active(list, source), "an uncharged power is not used");
        assert_eq!(list.objects[enemy].vision_spied_by[spy], 0);

        ctx.frame = 190;
        click(list, ctx, spy, b"CiaPower", source);
        assert!(spy_active(list, source), "a charged power is used");
        assert_eq!(list.objects[enemy].vision_spied_by[spy], 1);

        // Used at 190, it recharges until 280: a second click in between
        // leaves the spied count at one.
        ctx.frame = 195;
        click(list, ctx, spy, b"CiaPower", source);
        assert_eq!(
            list.objects[enemy].vision_spied_by[spy], 1,
            "a second click before the recharge does nothing"
        );
    });
}

#[test]
fn a_targeted_power_kind_is_not_used_by_a_no_target_click() {
    with_game(|list, ctx, [spy, foe]| {
        let source = spawn(list, ctx, spy, b"TargetedTower", [40.0, 40.0, 0.0]);
        let enemy = spawn(list, ctx, foe, b"FoeTower", [180.0, 160.0, 0.0]);
        ctx.frame = 190;
        click(list, ctx, spy, b"TargetedPower", source);
        assert!(!spy_active(list, source));
        assert_eq!(list.objects[enemy].vision_spied_by[spy], 0);
    });
}

const MSG_DO_SPECIAL_POWER_AT_LOCATION: i32 = 1041;

/// The player's `MSG_DO_SPECIAL_POWER_AT_LOCATION` from `source` at `at`,
/// with no angle and no object in the way.
fn click_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    power: &[u8],
    source: usize,
    at: [f32; 3],
) {
    let id = ctx.special_powers.find(power).expect("a power").id;
    let mut message = GameMessage::new(MSG_DO_SPECIAL_POWER_AT_LOCATION, player as i32);
    message.append_integer_argument(id as i32);
    message.append_location_argument(at);
    message.append_real_argument(0.0);
    message.append_object_id_argument(0);
    message.append_integer_argument(0);
    message.append_object_id_argument(list.objects[source].id);
    assert!(orders::handle(list, ctx, &message, &mut None).unwrap());
}

fn available_on_frame(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
            _ => None,
        })
        .expect("a special power timer")
}

// `AIGroup::groupDoSpecialPowerAtLocation` fires a member's module only
// when `ActionManager::canDoSpecialPowerAtLocation` (`CMD_FROM_PLAYER`,
// with the source requirements) allows it (`AIGroup.cpp:2705-2713`,
// `ActionManager.cpp:1460-1553`): the module must be fully charged, and a
// spy satellite's target must be on the map. A command center's second
// scan 90 frames after its first was refused by retail in a crafted
// replay, and the port fired it.
#[test]
fn a_location_power_waits_for_its_recharge_before_a_click_uses_it() {
    with_game(|list, ctx, [spy, _foe]| {
        let source = spawn(list, ctx, spy, b"TargetedTower", [40.0, 40.0, 0.0]);
        // Made at frame 100: not charged before 190.
        click_at(
            list,
            ctx,
            spy,
            b"TargetedPower",
            source,
            [100.0, 100.0, 0.0],
        );
        assert_eq!(
            available_on_frame(list, source),
            190,
            "an uncharged power is not used"
        );

        ctx.frame = 190;
        click_at(
            list,
            ctx,
            spy,
            b"TargetedPower",
            source,
            [100.0, 100.0, 0.0],
        );
        assert_eq!(
            available_on_frame(list, source),
            280,
            "a charged power is used"
        );

        ctx.frame = 195;
        click_at(
            list,
            ctx,
            spy,
            b"TargetedPower",
            source,
            [100.0, 100.0, 0.0],
        );
        assert_eq!(
            available_on_frame(list, source),
            280,
            "a second click before the recharge does nothing"
        );
    });
}

#[test]
fn a_spy_satellite_off_the_map_is_not_used() {
    with_game(|list, ctx, [spy, _foe]| {
        let source = spawn(list, ctx, spy, b"TargetedTower", [40.0, 40.0, 0.0]);
        ctx.frame = 190;
        // The map's extent is 200 by 200, and `isInRegionNoZ` is strict.
        click_at(
            list,
            ctx,
            spy,
            b"TargetedPower",
            source,
            [200.0, 100.0, 0.0],
        );
        assert_eq!(available_on_frame(list, source), 190);
        click_at(
            list,
            ctx,
            spy,
            b"TargetedPower",
            source,
            [199.0, 100.0, 0.0],
        );
        assert_eq!(available_on_frame(list, source), 280);
    });
}
