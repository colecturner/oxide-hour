// `VictoryConditions::update` returns immediately unless
// `TheRecorder->isMultiplayer()` and a local slot or observer exists
// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/ScriptEngine/VictoryConditions.cpp`
// update(), `.../Common/Recorder.cpp:1589`). `start_campaign_game` sets the
// single-player mode; `prepare_skirmish_game_sides`/`PlayerList::new_game`
// sets the skirmish mode.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::multiplayer::MultiplayerColor;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::game_logic::{prepare_skirmish_game_sides, start_campaign_game};
use oxide_hour_logic::player::{GameMode, NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const TEMPLATES: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PreferredColor = R:0 G:0 B:255
End
PlayerTemplate FactionObserver
  Side = Observer
  IsObserver = Yes
End
";

fn text(value: &str) -> DictValue {
    DictValue::AsciiString(value.as_bytes().to_vec())
}

fn dict(name_keys: &mut NameKeyGenerator, pairs: &[(&str, DictValue)]) -> Dict {
    let mut dict = Dict::default();
    for (name, value) in pairs {
        dict.set(name_keys.name_to_key(name.as_bytes()), value.clone());
    }
    dict
}

fn side(dict: Dict) -> SidesInfo {
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn read(name_keys: &mut NameKeyGenerator, dict: &Dict, name: &str) -> Option<Vec<u8>> {
    oxide_hour_logic::dict::ascii(dict, name_keys.name_to_key(name.as_bytes()))
}

fn output_color(data: &mut GameData) {
    data.multiplayer.colors.push(MultiplayerColor {
        color: 0xff00_ff00,
        color_night: 0xff00_00ff,
        ..MultiplayerColor::default()
    });
}

fn game_data() -> GameData {
    let mut data = GameData::default();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    output_color(&mut data);
    data
}

#[test]
fn a_campaign_game_does_not_track_victory() {
    let mut data = game_data();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    sides
        .sides
        .push(side(dict(&mut keys, &[("playerName", text(""))])));
    sides.sides.push(side(dict(
        &mut keys,
        &[
            ("playerName", text("Player_1")),
            ("playerFaction", text("FactionAmerica")),
            ("playerIsHuman", DictValue::Bool(true)),
        ],
    )));

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(7);
    {
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        start_campaign_game(
            &mut players,
            &mut teams,
            &mut sides,
            &mut ctx,
            &data.multiplayer,
            &mut random,
        )
        .unwrap();
    }

    assert_eq!(players.game_mode, GameMode::SinglePlayer);
    assert!(!players.victory_is_tracked());
}

#[test]
fn a_skirmish_game_tracks_victory() {
    let mut data = game_data();
    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);

    // The map's saved skirmish sides, as `prepareForMP_or_Skirmish` sees
    // them, and one occupied human slot.
    let mut sides = SidesList {
        sides: vec![
            side(dict(&mut keys, &[("playerName", text(""))])),
            side(dict(
                &mut keys,
                &[
                    ("playerName", text("SkirmishAmerica")),
                    ("playerFaction", text("FactionAmerica")),
                ],
            )),
        ],
        teams: Vec::new(),
    };
    let slot = dict(
        &mut keys,
        &[
            ("playerName", text("player0")),
            ("playerFaction", text("FactionAmerica")),
            ("playerIsHuman", DictValue::Bool(true)),
            ("playerAllies", text("")),
            ("playerEnemies", text("")),
            ("multiplayerStartIndex", DictValue::Int(0)),
        ],
    );
    {
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        prepare_skirmish_game_sides(&mut sides, &[slot], None, &templates, &mut ctx).unwrap();
    }
    sides.validate_sides(&mut keys).unwrap();

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    {
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    }

    assert!(sides
        .sides
        .iter()
        .any(|side| read(&mut keys, &side.dict, "playerName").as_deref() == Some(b"player0")));
    assert_eq!(players.game_mode, GameMode::Skirmish);
    assert!(players.skirmish_game_info);
    assert_ne!(players.local_slot_num, -1);
    assert!(players.victory_is_tracked());

    // The `m_localSlotNum == -1 && !m_isObserver` clause: an observer with
    // no local slot still passes, but no local slot and no observer does
    // not.
    players.local_slot_num = -1;
    players.players[players.local].observer = true;
    assert!(players.victory_is_tracked());
    players.players[players.local].observer = false;
    assert!(!players.victory_is_tracked());
}

#[test]
fn a_campaign_then_skirmish_on_the_same_player_list_tracks_victory() {
    let mut data = game_data();
    let mut keys = std::mem::take(&mut data.name_keys);

    // Game 1: a campaign on this PlayerList.
    let mut campaign_sides = SidesList::default();
    campaign_sides
        .sides
        .push(side(dict(&mut keys, &[("playerName", text(""))])));
    campaign_sides.sides.push(side(dict(
        &mut keys,
        &[
            ("playerName", text("Player_1")),
            ("playerFaction", text("FactionAmerica")),
            ("playerIsHuman", DictValue::Bool(true)),
        ],
    )));
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(7);
    {
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        start_campaign_game(
            &mut players,
            &mut teams,
            &mut campaign_sides,
            &mut ctx,
            &data.multiplayer,
            &mut random,
        )
        .unwrap();
    }
    assert_eq!(players.game_mode, GameMode::SinglePlayer);
    assert!(!players.victory_is_tracked());

    // Game 2: a skirmish on the same PlayerList. Retail re-reads the game
    // mode at each `startNewGame`; the campaign mode must not stick.
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut skirmish_sides = SidesList {
        sides: vec![
            side(dict(&mut keys, &[("playerName", text(""))])),
            side(dict(
                &mut keys,
                &[
                    ("playerName", text("SkirmishAmerica")),
                    ("playerFaction", text("FactionAmerica")),
                ],
            )),
        ],
        teams: Vec::new(),
    };
    let slot = dict(
        &mut keys,
        &[
            ("playerName", text("player0")),
            ("playerFaction", text("FactionAmerica")),
            ("playerIsHuman", DictValue::Bool(true)),
            ("playerAllies", text("")),
            ("playerEnemies", text("")),
            ("multiplayerStartIndex", DictValue::Int(0)),
        ],
    );
    {
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        prepare_skirmish_game_sides(&mut skirmish_sides, &[slot], None, &templates, &mut ctx)
            .unwrap();
    }
    skirmish_sides.validate_sides(&mut keys).unwrap();
    {
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players
            .new_game(&mut teams, &mut skirmish_sides, &mut ctx)
            .unwrap();
    }

    assert_eq!(players.game_mode, GameMode::Skirmish);
    assert!(players.skirmish_game_info);
    assert_ne!(players.local_slot_num, -1);
    assert!(players.victory_is_tracked());
}

#[test]
fn a_shell_or_unconnected_game_does_not_track_victory() {
    let mut data = game_data();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut players = PlayerList::new(&mut keys);
    players.local_slot_num = 1;

    players.game_mode = GameMode::SinglePlayer;
    players.network = true;
    players.skirmish_game_info = true;
    assert!(!players.victory_is_tracked());

    players.game_mode = GameMode::Shell;
    assert!(!players.victory_is_tracked());

    players.game_mode = GameMode::Skirmish;
    players.network = false;
    players.skirmish_game_info = false;
    assert!(!players.victory_is_tracked());

    players.network = true;
    assert!(players.victory_is_tracked());
}
