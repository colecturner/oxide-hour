// `Player::init`'s per-game reset: a second `newGame` must not reuse a
// previous mission's sciences, shared ready timers or AI flags.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const GAME: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PreferredColor = R:0 G:0 B:255
  ProductionCostChange = Tank 80%
End
Science STALE_SCIENCE
End
SpecialPower StalePower
  SharedSyncedTimer = Yes
  ReloadTime = 3000
End
Object StaleTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = StalePower
    StartsPaused = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

struct Fixture {
    data: GameData,
    keys: NameKeyGenerator,
    players: PlayerList,
    teams: TeamFactory,
    sides: SidesList,
}

impl Fixture {
    fn new_game(&mut self) {
        let mut ctx = NewGameContext {
            name_keys: &mut self.keys,
            player_templates: &mut self.data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &self.data.ranks,
            network: false,
            waypoints: &[],
        };
        self.players
            .new_game(&mut self.teams, &mut self.sides, &mut ctx)
            .unwrap();
    }
}

fn fixture() -> Fixture {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(GAME.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Player_1", true)] {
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
    for (name, owner) in [("team", ""), ("teamPlayer_1", "Player_1")] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"teamName", DictValue::AsciiString(name.into()));
        set(b"teamOwner", DictValue::AsciiString(owner.into()));
        set(b"teamIsSingleton", DictValue::Bool(true));
        sides.teams.push(dict);
    }
    let players = PlayerList::new(&mut keys);
    Fixture {
        data,
        keys,
        players,
        teams: TeamFactory::default(),
        sides,
    }
}

#[test]
fn a_second_new_game_resets_the_previous_mission() {
    let mut fixture = fixture();
    fixture.new_game();
    let tank = fixture.keys.name_to_key(b"Tank");
    assert_eq!(
        fixture.players.players[1]
            .production_cost_changes
            .get(&tank),
        Some(&(80.0 * 0.01))
    );
    assert_eq!(fixture.players.players[0].default_team, Some(0));
    assert_eq!(fixture.players.players[1].default_team, Some(1));

    // A previous mission's state, as a mission transition leaves it.
    let science = fixture.keys.name_to_key(b"STALE_SCIENCE");
    {
        let player = &mut fixture.players.players[1];
        player
            .special_power_ready_timers
            .push((b"StalePower".to_vec(), 1234));
        player.sciences_disabled.push(science);
        player.sciences_hidden.push(science);
        player.units_should_hunt = true;
        player.cash_bounty_percent = 0.25;
        player.skill_points_modifier = 7.0;
        player.radar_disabled = true;
        player.attacked_frame = 99;
    }

    fixture.new_game();
    let player = &fixture.players.players[1];
    assert!(player.special_power_ready_timers.is_empty());
    assert!(player.sciences_disabled.is_empty());
    assert!(player.sciences_hidden.is_empty());
    assert!(!player.units_should_hunt);
    assert_eq!(player.cash_bounty_percent, 0.0);
    assert_eq!(player.skill_points_modifier, 1.0);
    assert!(!player.radar_disabled);
    assert_eq!(player.attacked_frame, 0);
    // The ordinary team and template setup is unchanged by the reset.
    assert_eq!(fixture.players.players[0].default_team, Some(0));
    assert_eq!(fixture.players.players[1].default_team, Some(1));
    assert_eq!(
        fixture.players.players[1]
            .production_cost_changes
            .get(&tank),
        Some(&(80.0 * 0.01))
    );

    // A shared power asked for after the reset starts at the current
    // frame, not at the previous mission's stale ready frame. The
    // starts-paused constructor calls
    // `getOrStartSpecialPowerReadyFrame` through `getPercentReady`.
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut ctx = NewObjectContext {
        things: &fixture.data.things,
        locomotors: &fixture.data.locomotors,
        players: &mut fixture.players,
        teams: &mut fixture.teams,
        name_keys: &mut fixture.keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 500,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 10,
        upgrades: &fixture.data.upgrades,
        commands: &fixture.data.commands,
        ai_data: &fixture.data.ai_data,
        weapons: &fixture.data.weapons,
        ocls: &fixture.data.ocls,
        fx_lists: &fixture.data.fx_lists,
        crates: &fixture.data.crates,
        ranks: &fixture.data.ranks,
        special_powers: &fixture.data.special_powers,
        sciences: &fixture.data.sciences,
        armors: &fixture.data.armor,
        player_templates: &fixture.data.player_templates,
        body: BodyGlobals::new(&fixture.data.global_data),
        minefield: MinefieldGlobals::new(&fixture.data.global_data),
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    let template = ctx.things.find_index(b"StaleTower").expect("a template");
    let team = ctx.players.players[1].default_team.expect("a team");
    new_object(&mut list, &mut ctx, template, Some(team), 0).unwrap();
    assert_eq!(
        ctx.players.players[1].special_power_ready_timers,
        [(b"StalePower".to_vec(), 500)]
    );
}
