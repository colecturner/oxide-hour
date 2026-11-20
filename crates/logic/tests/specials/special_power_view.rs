// `SpecialPowerModule::createViewObject`: a location-triggered power makes
// `TheGlobalData.m_specialPowerViewObjectName` at the trigger location, on
// the controlling player's default team, with the power's `ViewObjectRange`
// as its shroud clearing range and its `ViewObjectDuration`, in parsed
// frames, as its `DeletionUpdate` lifetime. A locationless trigger that would
// make one keeps the explicit stop; with no creatable view object it still
// recharges.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_power::{
    do_special_power, do_special_power_at_location, set_special_power_view_object_name,
    SpecialPowerTimer,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponDaisyCutter
  ReloadTime = 30000
  ViewObjectRange = 250
  ViewObjectDuration = 30000
End
SpecialPower SuperweaponCarpetBomb
  ViewObjectRange = 250
  ViewObjectDuration = 40000
End
SpecialPower SuperweaponNeutronMissile
  ViewObjectRange = 250
  ViewObjectDuration = 40000
End
SpecialPower SuperweaponRangeZero
  ViewObjectRange = 0
  ViewObjectDuration = 30000
End
SpecialPower SuperweaponDurationZero
  ViewObjectRange = 250
  ViewObjectDuration = 0
End
ObjectCreationList SUPERWEAPON_Nothing
End
Object SuperweaponPing
  ShroudClearingRange = 150.0
  EditorSorting = SYSTEM
  KindOf = NO_COLLIDE IMMOBILE UNATTACKABLE INERT
  Body = ImmortalBody ModuleTag_01
    MaxHealth = 1
    InitialHealth = 1
  End
  Behavior = DeletionUpdate ModuleTag_02
    MinLifetime = 10000
    MaxLifetime = 10000
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 3.0
  GeometryIsSmall = No
End
Object ViewSourceDaisy
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponDaisyCutter
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ViewSourceCarpet
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponCarpetBomb
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ViewSourceNeutron
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponNeutronMissile
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ViewSourceRangeZero
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponRangeZero
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ViewSourceDurationZero
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponDurationZero
    OCL = SUPERWEAPON_Nothing
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ViewSourceNoLocation
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = BaikonurLaunchPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponDaisyCutter
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// A three-player game on a 200 by 200 map, with `name` as the
/// `GameData`'s `SpecialPowerViewObject` (empty for a test that wants none).
fn with_game<F>(view_object: &str, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let text = format!(
        "{OBJECTS}
GameData
  SpecialPowerViewObject = {view_object}
End
"
    );
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(text.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    // The original reads `TheGlobalData->m_specialPowerViewObjectName`
    // directly; the name the game data parsed is published for the power.
    set_special_power_view_object_name(&data.global_data.special_power_view_object_name);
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human);
}

fn spawn_for(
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

fn template_name<'a>(list: &ObjectList, ctx: &'a NewObjectContext<'_>, object: usize) -> &'a [u8] {
    &ctx.things.templates[list.objects[object].template].name
}

fn pings(list: &ObjectList, ctx: &NewObjectContext<'_>) -> Vec<usize> {
    (0..list.objects.len())
        .filter(|&object| {
            list.is_live(object) && template_name(list, ctx, object) == b"SuperweaponPing"
        })
        .collect()
}

fn timer(list: &ObjectList, object: usize) -> &SpecialPowerTimer {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer),
            _ => None,
        })
        .expect("a SpecialPowerModule")
}

fn deletion_die_frame(list: &ObjectList, object: usize) -> u32 {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match m.state {
            ModuleState::Deletion { die_frame } => Some(die_frame),
            _ => None,
        })
        .expect("a DeletionUpdate")
}

#[test]
fn a_location_trigger_makes_the_ping_at_the_trigger() {
    with_game("SuperweaponPing", |list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"ViewSourceDaisy", [100.0, 200.0, 0.0]);
        let trigger_frame = ctx.frame;
        let before = list.objects.len();
        let team = ctx.players.players[player].default_team.unwrap();

        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponDaisyCutter",
            [500.0, 600.0, 0.0],
        )
        .unwrap();

        assert_eq!(list.objects.len(), before + 1, "only the ping is made");
        let made = pings(list, ctx);
        assert_eq!(made.len(), 1);
        let ping = made[0];
        assert_eq!(
            template_name(list, ctx, ping),
            b"SuperweaponPing",
            "the global view object name"
        );
        assert_eq!(list.objects[ping].position, [500.0, 600.0, 0.0]);
        assert_eq!(list.objects[ping].team, team);
        // The template's own 150.0 is overridden by the power's range.
        assert_eq!(list.objects[ping].shroud_clearing_range, 250.0);
        // 30000 ms is 900 frames at 30 Hz, not 30000.
        assert_eq!(
            deletion_die_frame(list, ping),
            trigger_frame + 900,
            "the parsed ViewObjectDuration, in frames"
        );
        // The recharge still starts at the trigger frame, after the ping.
        assert_eq!(timer(list, source).available_on_frame, trigger_frame + 900);
    });
}

#[test]
fn other_superweapons_use_their_own_parsed_durations() {
    with_game("SuperweaponPing", |list, ctx, player| {
        ctx.frame = 50;
        let carpet = spawn_for(list, ctx, player, b"ViewSourceCarpet", [100.0, 100.0, 0.0]);
        do_special_power_at_location(
            list,
            ctx,
            carpet,
            b"SuperweaponCarpetBomb",
            [300.0, 300.0, 0.0],
        )
        .unwrap();
        let carpet_ping = *pings(list, ctx).last().expect("a ping");
        assert_eq!(deletion_die_frame(list, carpet_ping), 50 + 1200);

        ctx.frame = 70;
        let neutron = spawn_for(list, ctx, player, b"ViewSourceNeutron", [100.0, 100.0, 0.0]);
        do_special_power_at_location(
            list,
            ctx,
            neutron,
            b"SuperweaponNeutronMissile",
            [100.0, 600.0, 0.0],
        )
        .unwrap();
        let neutron_ping = *pings(list, ctx).last().expect("a ping");
        assert_eq!(deletion_die_frame(list, neutron_ping), 70 + 1200);
        assert_eq!(pings(list, ctx).len(), 2);
    });
}

#[test]
fn a_zero_range_or_duration_power_makes_no_ping() {
    with_game("SuperweaponPing", |list, ctx, player| {
        ctx.frame = 100;
        let range_zero = spawn_for(
            list,
            ctx,
            player,
            b"ViewSourceRangeZero",
            [100.0, 100.0, 0.0],
        );
        do_special_power_at_location(
            list,
            ctx,
            range_zero,
            b"SuperweaponRangeZero",
            [200.0, 200.0, 0.0],
        )
        .unwrap();

        let duration_zero = spawn_for(
            list,
            ctx,
            player,
            b"ViewSourceDurationZero",
            [100.0, 100.0, 0.0],
        );
        do_special_power_at_location(
            list,
            ctx,
            duration_zero,
            b"SuperweaponDurationZero",
            [250.0, 250.0, 0.0],
        )
        .unwrap();

        assert!(pings(list, ctx).is_empty());
    });
}

#[test]
fn an_empty_name_or_missing_template_is_a_no_op() {
    with_game("NoSuchViewObject", |list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"ViewSourceDaisy", [100.0, 100.0, 0.0]);
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponDaisyCutter",
            [200.0, 200.0, 0.0],
        )
        .unwrap();
        assert!(pings(list, ctx).is_empty());

        // The empty `SpecialPowerViewObject` is the original's no-op too.
        set_special_power_view_object_name(b"");
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponDaisyCutter",
            [300.0, 300.0, 0.0],
        )
        .unwrap();
        assert!(pings(list, ctx).is_empty());
    });
}

#[test]
fn a_locationless_trigger_still_stops_by_name() {
    with_game("SuperweaponPing", |list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(
            list,
            ctx,
            player,
            b"ViewSourceNoLocation",
            [100.0, 100.0, 0.0],
        );
        let before = timer(list, source).available_on_frame;
        let error = do_special_power(list, ctx, source, b"SuperweaponDaisyCutter")
            .expect_err("no location to place the view object");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("view object"));
        assert!(pings(list, ctx).is_empty());
        // The stop comes before the recharge, as the original's crash would.
        assert_eq!(timer(list, source).available_on_frame, before);
    });
}

#[test]
fn a_locationless_trigger_without_a_creatable_view_object_still_recharges() {
    with_game("NoSuchViewObject", |list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(
            list,
            ctx,
            player,
            b"ViewSourceNoLocation",
            [100.0, 100.0, 0.0],
        );
        // `createViewObject` returns at its missing-template guard before it
        // ever reads the NULL location, so the notice and recharge still run.
        do_special_power(list, ctx, source, b"SuperweaponDaisyCutter").unwrap();
        assert!(pings(list, ctx).is_empty());
        assert_eq!(timer(list, source).available_on_frame, 100 + 900);

        // An empty `SpecialPowerViewObject` is the same early return.
        set_special_power_view_object_name(b"");
        ctx.frame = 150;
        do_special_power(list, ctx, source, b"SuperweaponDaisyCutter").unwrap();
        assert!(pings(list, ctx).is_empty());
        assert_eq!(timer(list, source).available_on_frame, 150 + 900);
    });
}
