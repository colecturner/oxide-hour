// Regression for `Player::becomingTeamMember`: `Object::findUpdateModule`
// returns the first `AutoDepositUpdate`, so duplicate modules on a modded
// object do not all refill their timers and pay their capture bonuses.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::capture::set_team;
use oxide_hour_logic::deposit::AutoDeposit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object RefillingDerrick
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AutoDepositUpdate ModuleTag_DepositA
    DepositTiming = 100
    DepositAmount = 10
    InitialCaptureBonus = 25
  End
  Behavior = AutoDepositUpdate ModuleTag_DepositB
    DepositTiming = 300
    DepositAmount = 7
    InitialCaptureBonus = 40
  End
End
";

fn deposits(list: &ObjectList, object: usize) -> Vec<AutoDeposit> {
    list.objects[object]
        .modules
        .iter()
        .filter_map(|m| match &m.state {
            ModuleState::AutoDeposit(d) => Some(d.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn only_the_first_duplicate_auto_deposit_refills_and_awards_on_capture() {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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

    let template = data.things.find_index(b"RefillingDerrick").unwrap();
    let neutral_team = players.players[0].default_team.unwrap();
    let player_team = players.players[1].default_team.unwrap();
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
    let object = new_object(&mut list, &mut ctx, template, Some(neutral_team), 0).unwrap();

    // Both modules start their own timers: 100 ms and 300 ms.
    let initial = deposits(&list, object);
    assert_eq!(initial.len(), 2);
    assert_eq!(
        initial,
        [
            AutoDeposit {
                deposit_on_frame: 3,
                award_initial_capture_bonus: false,
                initialized: false,
            },
            AutoDeposit {
                deposit_on_frame: 9,
                award_initial_capture_bonus: false,
                initialized: false,
            },
        ]
    );

    // Neutral ownership sets each module's flag after its first deposit
    // frame, while both skip the actual deposit.
    let mut updates = 0;
    while !deposits(&list, object).iter().all(|d| d.initialized) {
        update_objects(&mut list, &mut ctx).unwrap();
        updates += 1;
        assert!(updates < 20, "both deposit modules initialized");
    }
    assert_eq!(ctx.frame, 10);
    let before_capture = deposits(&list, object);
    assert_eq!(before_capture[0].deposit_on_frame, 12);
    assert_eq!(before_capture[1].deposit_on_frame, 18);

    // Capturing finds only the first AutoDepositUpdate: its timer restarts
    // and its 25 bonus is paid; the second module is untouched.
    let money = ctx.players.players[1].money;
    let earned = ctx.players.players[1].money_earned;
    set_team(&mut list, &mut ctx, object, player_team).unwrap();
    assert_eq!(ctx.players.players[1].money, money + 25);
    assert_eq!(ctx.players.players[1].money_earned, earned + 25);
    let after_capture = deposits(&list, object);
    assert_eq!(after_capture[0].deposit_on_frame, 13);
    assert!(!after_capture[0].award_initial_capture_bonus);
    assert_eq!(after_capture[1].deposit_on_frame, 18);
    assert!(after_capture[1].award_initial_capture_bonus);

    // At the first module's new timer only it deposits (10, not 17), and
    // the score keeper still counts only its amount.
    for _ in 0..4 {
        update_objects(&mut list, &mut ctx).unwrap();
    }
    assert_eq!(ctx.frame, 14);
    assert_eq!(ctx.players.players[1].money, money + 35);
    assert_eq!(ctx.players.players[1].money_earned, earned + 35);
    let after_deposit = deposits(&list, object);
    assert_eq!(after_deposit[0].deposit_on_frame, 16);
    assert_eq!(after_deposit[1].deposit_on_frame, 18);

    // Leaving and rejoining refills the first timer but pays no second
    // bonus; the later duplicate remains untouched.
    set_team(&mut list, &mut ctx, object, neutral_team).unwrap();
    set_team(&mut list, &mut ctx, object, player_team).unwrap();
    assert_eq!(ctx.players.players[1].money, money + 35);
    assert_eq!(ctx.players.players[1].money_earned, earned + 35);
    let after_recapture = deposits(&list, object);
    assert_eq!(after_recapture[0].deposit_on_frame, 17);
    assert_eq!(after_recapture[1].deposit_on_frame, 18);
}
