// `CashHackSpecialPower::doSpecialPowerAtObject`: the base
// `SpecialPowerModule` trigger and recharge, then the stolen cash and the
// source player's earned money. The location form is a no-op.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button_at_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::special_power::{
    do_special_power, do_special_power_at_location, do_special_power_at_object, SpecialPowerTimer,
};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptList};
use iron_dunes_map::script_templates::condition;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// The stock `SuperweaponCashHack` template and China command center module,
/// with the stock ReloadTime of 240000 ms and the stock amount and upgrades.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SCIENCE_CashHack2
End
Science SCIENCE_CashHack3
End
SpecialPower SuperweaponCashHack
  SharedSyncedTimer = Yes
  ReloadTime = 240000
End
CommandButton Command_CashHack
  Command = SPECIAL_POWER
  SpecialPower = SuperweaponCashHack
End
Object ChinaCommandCenter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = CashHackSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponCashHack
    MoneyAmount = 1000
    UpgradeMoneyAmount = SCIENCE_CashHack3 4000
    UpgradeMoneyAmount = SCIENCE_CashHack2 2000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ChinaCommandCenterPaused
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = CashHackSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponCashHack
    MoneyAmount = 1000
    UpgradeMoneyAmount = SCIENCE_CashHack3 4000
    UpgradeMoneyAmount = SCIENCE_CashHack2 2000
    StartsPaused = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object CashHackTarget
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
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

/// The player's shared ready frame for the power, if it has been started.
fn player_ready_frame(ctx: &NewObjectContext<'_>, player: usize, power: &[u8]) -> Option<u32> {
    ctx.players.players[player]
        .special_power_ready_timers
        .iter()
        .find_map(|(name, frame)| (name == power).then_some(*frame))
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int: 0,
        real: 0.0,
        string: name.to_vec(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

/// Ask whether the player's power is ready, as the control bar and the
/// `SKIRMISH_SPECIAL_POWER_READY` script condition do. The first query starts
/// a shared power's player timer, ready now.
fn prime_shared_power(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: &[u8],
    power: &[u8],
) {
    let scripts = ScriptList {
        scripts: vec![Script {
            name: b"Ready".to_vec(),
            comment: Vec::new(),
            condition_comment: Vec::new(),
            action_comment: Vec::new(),
            is_active: true,
            is_one_shot: true,
            easy: true,
            normal: true,
            hard: true,
            is_subroutine: false,
            delay_evaluation_seconds: 0,
            or_conditions: vec![vec![Condition {
                condition_type: condition::SKIRMISH_SPECIAL_POWER_READY,
                parameters: vec![name_parameter(player), name_parameter(power)],
            }]],
            actions: Vec::new(),
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    };
    list.scripts = Some(iron_dunes_logic::script_engine::new_map(
        &*ctx.teams,
        &mut *ctx.name_keys,
        &mut *ctx.random,
        &[None, Some(&scripts)],
    ));
    update_objects(list, ctx).unwrap();
}

fn set_money(ctx: &mut NewObjectContext<'_>, player: usize, money: u32) {
    let p = &mut ctx.players.players[player];
    p.money = money;
    p.money_earned = 0;
}

#[test]
fn cash_hack_steals_the_default_and_recharges_the_shared_timer() {
    with_game(|list, ctx, human, computer| {
        let source = spawn(list, ctx, b"ChinaCommandCenter", human, 0);
        let target = spawn(list, ctx, b"CashHackTarget", computer, 0);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 1500);
        // The command bar's readiness query starts the shared player timer.
        prime_shared_power(list, ctx, b"Human", b"SuperweaponCashHack");
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(0)
        );

        ctx.frame = 100;
        do_special_power_at_object(list, ctx, source, b"SuperweaponCashHack", target).unwrap();

        assert_eq!(ctx.players.players[human].money, 1000);
        assert_eq!(ctx.players.players[computer].money, 500);
        assert_eq!(ctx.players.players[human].money_earned, 1000);
        // SuperweaponCashHack is a SharedSyncedTimer, and its stock
        // ReloadTime is 240000 ms = 7200 logic frames.
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(100 + 7200)
        );
    });
}

#[test]
fn cash_hack_takes_only_what_the_target_player_has() {
    with_game(|list, ctx, human, computer| {
        ctx.frame = 30;
        let source = spawn(list, ctx, b"ChinaCommandCenter", human, 0);
        let target = spawn(list, ctx, b"CashHackTarget", computer, 0);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 400);

        do_special_power_at_object(list, ctx, source, b"SuperweaponCashHack", target).unwrap();

        assert_eq!(ctx.players.players[human].money, 400);
        assert_eq!(ctx.players.players[computer].money, 0);
        assert_eq!(ctx.players.players[human].money_earned, 400);
    });
}

#[test]
fn cash_hack_uses_the_first_upgrade_science_the_player_has() {
    // (the player's sciences, the amount stolen)
    let cases: [(&[&[u8]], u32); 4] = [
        (&[], 1000),
        (&[b"SCIENCE_CashHack2"], 2000),
        (&[b"SCIENCE_CashHack3"], 4000),
        // The stock INI lists CashHack3 before CashHack2, so CashHack3 is
        // the first match when the player has both.
        (&[b"SCIENCE_CashHack2", b"SCIENCE_CashHack3"], 4000),
    ];
    for (sciences, expected) in cases {
        with_game(|list, ctx, human, computer| {
            ctx.players.players[human].sciences.clear();
            for science in sciences {
                let key = ctx.name_keys.name_to_key(science);
                ctx.players.players[human].sciences.push(key);
            }
            ctx.frame = 10;
            let source = spawn(list, ctx, b"ChinaCommandCenter", human, 0);
            let target = spawn(list, ctx, b"CashHackTarget", computer, 0);
            set_money(ctx, human, 0);
            set_money(ctx, computer, 5000);

            do_special_power_at_object(list, ctx, source, b"SuperweaponCashHack", target).unwrap();

            assert_eq!(ctx.players.players[human].money, expected, "{sciences:?}");
            assert_eq!(
                ctx.players.players[computer].money,
                5000 - expected,
                "{sciences:?}"
            );
            assert_eq!(
                ctx.players.players[human].money_earned, expected as i32,
                "{sciences:?}"
            );
        });
    }
}

#[test]
fn a_disabled_cash_hack_steals_nothing_and_does_not_recharge() {
    with_game(|list, ctx, human, computer| {
        let source = spawn(list, ctx, b"ChinaCommandCenter", human, 0);
        let target = spawn(list, ctx, b"CashHackTarget", computer, 0);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 1500);
        prime_shared_power(list, ctx, b"Human", b"SuperweaponCashHack");
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(0)
        );
        list.objects[source].disabled_mask = 1;

        ctx.frame = 50;
        do_special_power_at_object(list, ctx, source, b"SuperweaponCashHack", target).unwrap();

        assert_eq!(ctx.players.players[human].money, 0);
        assert_eq!(ctx.players.players[computer].money, 1500);
        assert_eq!(ctx.players.players[human].money_earned, 0);
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(0)
        );
    });
}

#[test]
fn the_location_form_steals_nothing_and_does_not_recharge() {
    with_game(|list, ctx, human, computer| {
        let source = spawn(list, ctx, b"ChinaCommandCenter", human, 0);
        let _target = spawn(list, ctx, b"CashHackTarget", computer, 0);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 1500);
        prime_shared_power(list, ctx, b"Human", b"SuperweaponCashHack");
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(0)
        );

        ctx.frame = 50;
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponCashHack",
            [100.0, 200.0, 0.0],
        )
        .unwrap();

        assert_eq!(ctx.players.players[human].money, 0);
        assert_eq!(ctx.players.players[computer].money, 1500);
        assert_eq!(ctx.players.players[human].money_earned, 0);
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(0)
        );
    });
}

#[test]
fn a_paused_cash_hack_still_steals_but_does_not_recharge() {
    with_game(|list, ctx, human, computer| {
        // A starts-paused shared power starts the player's ready frame when
        // it is constructed, through `pauseCountdown(TRUE)`.
        ctx.frame = 10;
        let source = spawn(list, ctx, b"ChinaCommandCenterPaused", human, 0);
        let target = spawn(list, ctx, b"CashHackTarget", computer, 0);
        assert_eq!(timer(list, source).paused_count, 1);
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(10)
        );
        set_money(ctx, human, 0);
        set_money(ctx, computer, 1500);

        // The base returns while paused, then CashHack's own code steals.
        ctx.frame = 100;
        do_special_power_at_object(list, ctx, source, b"SuperweaponCashHack", target).unwrap();

        assert_eq!(ctx.players.players[human].money, 1000);
        assert_eq!(ctx.players.players[computer].money, 500);
        assert_eq!(ctx.players.players[human].money_earned, 1000);
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(10)
        );
    });
}

#[test]
fn a_forced_cash_hack_without_a_target_only_recharges() {
    with_game(|list, ctx, human, _| {
        let source = spawn(list, ctx, b"ChinaCommandCenter", human, 0);
        set_money(ctx, human, 0);
        prime_shared_power(list, ctx, b"Human", b"SuperweaponCashHack");

        ctx.frame = 100;
        do_special_power(list, ctx, source, b"SuperweaponCashHack").unwrap();

        assert_eq!(ctx.players.players[human].money, 0);
        assert_eq!(ctx.players.players[human].money_earned, 0);
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(100 + 7200)
        );
    });
}

#[test]
fn a_cash_hack_command_button_uses_the_object_form() {
    with_game(|list, ctx, human, computer| {
        let source = spawn(list, ctx, b"ChinaCommandCenter", human, 0);
        let target = spawn(list, ctx, b"CashHackTarget", computer, 0);
        set_money(ctx, human, 0);
        set_money(ctx, computer, 1500);
        prime_shared_power(list, ctx, b"Human", b"SuperweaponCashHack");
        let button = ctx
            .commands
            .find_button(b"Command_CashHack")
            .expect("the Cash Hack button");

        ctx.frame = 100;
        do_command_button_at_object(list, ctx, source, button, target, CommandSource::Script)
            .unwrap();

        assert_eq!(ctx.players.players[human].money, 1000);
        assert_eq!(ctx.players.players[computer].money, 500);
        assert_eq!(ctx.players.players[human].money_earned, 1000);
        assert_eq!(
            player_ready_frame(ctx, human, b"SuperweaponCashHack"),
            Some(100 + 7200)
        );
    });
}
