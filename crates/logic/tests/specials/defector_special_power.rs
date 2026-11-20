// `DefectorSpecialPower::doSpecialPowerAtObject`: the base
// `SpecialPowerModule` trigger and recharge, then the target defects to the
// source player's default team for the power template's `DetectionTime`.
// The location form is a no-op, and the stock default detection time is
// 10000 ms (300 logic frames).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::capture::is_undetected_defector;
use oxide_hour_logic::command_button::do_command_button_at_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_power::{
    do_special_power_at_location, do_special_power_at_object, SpecialPowerTimer,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SpecialPowerDefector
  ReloadTime = 1000
  DetectionTime = 5000
End
SpecialPower SpecialPowerDefectorDefault
  ReloadTime = 1000
End
CommandButton Command_DefectorDefault
  Command = SPECIAL_POWER
  SpecialPower = SpecialPowerDefectorDefault
End
Object DefectorSource
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DefectorSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SpecialPowerDefector
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DefectorSourcePaused
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DefectorSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SpecialPowerDefector
    StartsPaused = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DefectorSourceDefault
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DefectorSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SpecialPowerDefectorDefault
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DefectorTarget
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    oxide_hour_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
    status: u128,
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    new_object(list, ctx, template(ctx, name), Some(team), status).unwrap()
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

#[test]
fn a_defector_takes_an_enemy_building_for_the_sources_default_team() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let source = spawn(list, ctx, b"DefectorSource", human, 0);
        let target = spawn(list, ctx, b"DefectorTarget", computer, 0);
        // ReloadTime 1000 ms is 30 logic frames.
        assert_eq!(timer(list, source).available_on_frame, 30);
        assert_eq!(list.objects[target].team, computer_team);

        // Triggering later than the spawn frame keeps the post-call recharge
        // distinct from the constructor's startPowerRecharge.
        ctx.frame = 7;
        do_special_power_at_object(list, ctx, source, b"SpecialPowerDefector", target).unwrap();

        assert_eq!(list.objects[target].team, human_team);
        assert!(is_undetected_defector(list, target));
        // DetectionTime 5000 ms is 150 logic frames, from the trigger frame.
        assert_eq!(list.objects[target].defection_detection_end, 7 + 150);
        // The base power triggered and recharged its local timer.
        assert_eq!(timer(list, source).available_on_frame, 7 + 30);
    });
}

#[test]
fn the_defector_status_lasts_149_helper_updates_and_clears_on_the_150th() {
    with_game(|list, ctx, human, computer| {
        let source = spawn(list, ctx, b"DefectorSource", human, 0);
        let target = spawn(list, ctx, b"DefectorTarget", computer, 0);
        do_special_power_at_object(list, ctx, source, b"SpecialPowerDefector", target).unwrap();
        assert_eq!(list.objects[target].defection_detection_end, 150);

        // The helper wakes for the first time on frame 1; the frame-0 pass
        // only advances the clock.
        update_objects(list, ctx).unwrap();
        assert_eq!(ctx.frame, 1);
        for _ in 0..149 {
            update_objects(list, ctx).unwrap();
            assert!(is_undetected_defector(list, target));
        }
        assert_eq!(ctx.frame, 150);
        assert!(is_undetected_defector(list, target));

        // Its 150th update is at the absolute end frame.
        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, target));
        assert_eq!(list.objects[target].defection_detection_end, 0);
    });
}

#[test]
fn the_stock_default_detection_time_is_300_frames() {
    with_game(|list, ctx, human, computer| {
        let source = spawn(list, ctx, b"DefectorSourceDefault", human, 0);
        let target = spawn(list, ctx, b"DefectorTarget", computer, 0);
        assert_eq!(
            ctx.special_powers
                .find(b"SpecialPowerDefectorDefault")
                .unwrap()
                .detection_time,
            300
        );
        let button = ctx
            .commands
            .find_button(b"Command_DefectorDefault")
            .expect("the defector button");

        ctx.frame = 7;
        do_command_button_at_object(list, ctx, source, button, target, CommandSource::Script)
            .unwrap();

        assert!(is_undetected_defector(list, target));
        assert_eq!(list.objects[target].defection_detection_end, 7 + 300);
        assert_eq!(timer(list, source).available_on_frame, 7 + 30);
    });
}

#[test]
fn a_disabled_defector_leaves_the_target_alone_and_does_not_recharge() {
    with_game(|list, ctx, human, computer| {
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let source = spawn(list, ctx, b"DefectorSource", human, 0);
        let target = spawn(list, ctx, b"DefectorTarget", computer, 0);
        assert_eq!(timer(list, source).available_on_frame, 30);
        list.objects[source].disabled_mask = 1;

        ctx.frame = 50;
        do_special_power_at_object(list, ctx, source, b"SpecialPowerDefector", target).unwrap();

        assert_eq!(list.objects[target].team, computer_team);
        assert!(!is_undetected_defector(list, target));
        assert_eq!(list.objects[target].defection_detection_end, 0);
        assert_eq!(timer(list, source).available_on_frame, 30);
    });
}

#[test]
fn a_paused_defector_still_defects_but_does_not_trigger_or_recharge() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let source = spawn(list, ctx, b"DefectorSourcePaused", human, 0);
        let target = spawn(list, ctx, b"DefectorTarget", computer, 0);
        assert_eq!(timer(list, source).paused_count, 1);
        assert_eq!(timer(list, source).available_on_frame, 30);

        // `DefectorSpecialPower::doSpecialPowerAtObject` continues after the
        // base call, so the base skips only its intent, trigger and recharge.
        ctx.frame = 100;
        do_special_power_at_object(list, ctx, source, b"SpecialPowerDefector", target).unwrap();

        assert_eq!(list.objects[target].team, human_team);
        assert!(is_undetected_defector(list, target));
        assert_eq!(list.objects[target].defection_detection_end, 100 + 150);
        assert_eq!(timer(list, source).paused_count, 1);
        assert_eq!(timer(list, source).available_on_frame, 30);
    });
}

#[test]
fn the_location_form_does_nothing_and_does_not_recharge() {
    with_game(|list, ctx, human, computer| {
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let source = spawn(list, ctx, b"DefectorSource", human, 0);
        let target = spawn(list, ctx, b"DefectorTarget", computer, 0);
        assert_eq!(timer(list, source).available_on_frame, 30);

        ctx.frame = 50;
        let pos = list.objects[target].position;
        do_special_power_at_location(list, ctx, source, b"SpecialPowerDefector", pos).unwrap();

        assert_eq!(list.objects[target].team, computer_team);
        assert!(!is_undetected_defector(list, target));
        assert_eq!(list.objects[target].defection_detection_end, 0);
        assert_eq!(timer(list, source).available_on_frame, 30);
    });
}

#[test]
fn a_same_team_target_is_not_defected_but_the_power_triggers_and_recharges() {
    with_game(|list, ctx, human, _| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let source = spawn(list, ctx, b"DefectorSource", human, 0);
        let target = spawn(list, ctx, b"DefectorTarget", human, 0);

        ctx.frame = 100;
        do_special_power_at_object(list, ctx, source, b"SpecialPowerDefector", target).unwrap();

        assert_eq!(list.objects[target].team, human_team);
        assert!(!is_undetected_defector(list, target));
        assert_eq!(list.objects[target].defection_detection_end, 0);
        // `SpecialPowerModule` returns early only for paused or disabled, so
        // a refused defection still triggers and recharges the power.
        assert_eq!(timer(list, source).available_on_frame, 100 + 30);
    });
}
