//! `Object::initObject`'s `setReceivingDifficultyBonus(TRUE)` and
//! `Player::friend_applyDifficultyBonusesForObject`
//! (`reference/ea-Object.cpp:545-548`, `:2055-2063`,
//! `reference/ea-Player.cpp:3370-3402`): in a single player game every new
//! object gets its controller's `SOLO_<HUMAN|AI>_<difficulty>` weapon bonus,
//! and its max health is scaled by `<Human|AI>SoloPlayerHealthBonus_*`,
//! preserving the health ratio. Other game modes get neither. A campaign
//! or challenge map's AI objects carry `SOLO_AI_NORMAL` (bit 20) from frame
//! 1 in retail's per-object CRC dump.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{GameMode, NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `WEAPONBONUSCONDITION_SOLO_HUMAN_NORMAL` and `SOLO_AI_NORMAL`.
const SOLO_HUMAN_NORMAL: u32 = 1 << 17;
const SOLO_AI_NORMAL: u32 = 1 << 20;

const DATA: &str = "\
GameData
  HumanSoloPlayerHealthBonus_Normal = 100%
  AISoloPlayerHealthBonus_Normal = 150%
End
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Bunker
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
End
";

fn with_game<F>(mode: GameMode, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(DATA.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Enemy", false)] {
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
    players.game_mode = mode;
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
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, player: usize) -> usize {
    let template = ctx.things.find_index(b"Bunker").expect("a template");
    let team = ctx.players.players[player].default_team;
    new_object(list, ctx, template, team, 0).unwrap()
}

#[test]
fn a_single_player_games_objects_take_their_players_difficulty_bonuses() {
    with_game(GameMode::SinglePlayer, |list, ctx| {
        let (human, enemy) = (1, 2);
        let mine = spawn(list, ctx, human);
        let theirs = spawn(list, ctx, enemy);
        assert!(list.objects[mine].is_receiving_difficulty_bonus);
        assert_eq!(list.objects[mine].weapon_bonus_condition, SOLO_HUMAN_NORMAL);
        assert_eq!(body::max_health(&list.objects[mine]), 200.0);
        assert!(list.objects[theirs].is_receiving_difficulty_bonus);
        assert_eq!(list.objects[theirs].weapon_bonus_condition, SOLO_AI_NORMAL);
        // 200 * 150%, the current health keeping its full ratio.
        assert_eq!(body::max_health(&list.objects[theirs]), 300.0);
        assert_eq!(body::health(&list.objects[theirs]), 300.0);
    });
}

#[test]
fn other_game_modes_take_no_difficulty_bonus() {
    with_game(GameMode::Skirmish, |list, ctx| {
        let theirs = spawn(list, ctx, 2);
        // The flag is still turned on; only its effect needs a single
        // player game.
        assert!(list.objects[theirs].is_receiving_difficulty_bonus);
        assert_eq!(list.objects[theirs].weapon_bonus_condition, 0);
        assert_eq!(body::max_health(&list.objects[theirs]), 200.0);
    });
}
