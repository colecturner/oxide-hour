// The skirmish player's two names: `Player::initFromDict` replaces
// `m_playerName` with the qualified skirmish side name but keeps
// `m_playerNameKey` at the slot's unqualified `pname`. Teams copied by
// `initFromDict` keep that unqualified owner, so `TeamFactory::initFromSides`
// finds the skirmish AI rather than the neutral player.
//
// reference/ea-Player.cpp:923-955 (qualified `m_playerName`, `pname` team
// owners), reference/ea-PlayerList.cpp:129-171 (players made from sides),
// reference/ea-Team.cpp:222-252 (`findPlayerWithNameKey` by team owner).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::game_logic::prepare_skirmish_game_sides;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{AiKind, NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::script_engine;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::script::{
    Condition, Parameter, Script, ScriptAction, ScriptList, ScriptTemplateKeys,
};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::sides::{BuildListInfo, SidesInfo, SidesList};
use std::io;
use std::path::Path;

/// The pieces the team ownership and `BUILD_TEAM` checks need, with names
/// from the stock America side.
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
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  CommandSet = BarracksSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 9
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:20 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object Dozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object AmericaTankCrusader
  KindOf = VEHICLE
  BuildCost = 800
  BuildTime = 1.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
CommandButton Command_Dozer
  Command = UNIT_BUILD
  Object = Dozer
End
CommandSet BarracksSet
  1 = Command_Dozer
End
";

fn text(value: &str) -> DictValue {
    DictValue::AsciiString(value.as_bytes().to_vec())
}

fn dict(keys: &mut NameKeyGenerator, pairs: &[(&str, DictValue)]) -> Dict {
    let mut dict = Dict::default();
    for (name, value) in pairs {
        dict.set(keys.name_to_key(name.as_bytes()), value.clone());
    }
    dict
}

fn read(keys: &mut NameKeyGenerator, dict: &Dict, name: &str) -> Option<Vec<u8>> {
    match dict.get(keys.name_to_key(name.as_bytes())) {
        Some(DictValue::AsciiString(value)) => Some(value.clone()),
        _ => None,
    }
}

fn side(
    keys: &mut NameKeyGenerator,
    name: &str,
    faction: &str,
    scripts: Option<ScriptList>,
) -> SidesInfo {
    SidesInfo {
        dict: dict(
            keys,
            &[("playerName", text(name)), ("playerFaction", text(faction))],
        ),
        scripts,
        ..SidesInfo::default()
    }
}

/// `GameLogic::startNewGame`'s slot dictionary: `player<i>` with the
/// unqualified name, the America faction and the skirmish mark.
fn slot(keys: &mut NameKeyGenerator, index: usize, human: bool) -> Dict {
    dict(
        keys,
        &[
            ("playerName", text(&format!("player{index}"))),
            ("playerFaction", text("FactionAmerica")),
            ("playerIsHuman", DictValue::Bool(human)),
            ("playerIsSkirmish", DictValue::Bool(true)),
            ("playerAllies", text("")),
            ("playerEnemies", text("")),
            ("multiplayerStartIndex", DictValue::Int(index as i32)),
        ],
    )
}

fn team(keys: &mut NameKeyGenerator, name: &str, owner: &str, singleton: bool, unit: &str) -> Dict {
    dict(
        keys,
        &[
            ("teamName", text(name)),
            ("teamOwner", text(owner)),
            ("teamIsSingleton", DictValue::Bool(singleton)),
            ("teamUnitType1", text(unit)),
            ("teamUnitMinCount1", DictValue::Int(1)),
            ("teamUnitMaxCount1", DictValue::Int(1)),
        ],
    )
}

fn script(name: &str, actions: Vec<ScriptAction>) -> Script {
    Script {
        name: name.as_bytes().to_vec(),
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
            condition_type: condition::CONDITION_TRUE,
            parameters: Vec::new(),
        }]],
        actions,
        false_actions: Vec::new(),
    }
}

fn script_list(name: &str) -> ScriptList {
    ScriptList {
        scripts: vec![script(name, Vec::new())],
        groups: Vec::new(),
    }
}

fn new_context<'a>(data: &'a mut GameData, keys: &'a mut NameKeyGenerator) -> NewGameContext<'a> {
    NewGameContext {
        name_keys: keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: data.global_data.default_starting_cash,
        game_info_starting_cash: None,
        force_skirmish_ai: data.ai_data.force_skirmish_ai,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    }
}

#[test]
fn copied_skirmish_teams_belong_to_the_ai_and_build_team_queues_there() -> io::Result<()> {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);

    // The map's saved skirmish side still has a script, so
    // `prepareForMP_or_Skirmish` keeps its teams (the standard skirmish
    // file's America teams stand in for these). `teamSkirmishAmerica` is
    // the stock default team and `USA CT - Tank 1` one of its copied teams.
    let mut sides = SidesList {
        sides: vec![
            side(&mut keys, "", "", None),
            side(
                &mut keys,
                "SkirmishAmerica",
                "FactionAmerica",
                Some(script_list("MapBuild")),
            ),
        ],
        teams: vec![
            team(
                &mut keys,
                "teamSkirmishAmerica",
                "SkirmishAmerica",
                true,
                "Dozer",
            ),
            team(
                &mut keys,
                "USA CT - Tank 1",
                "SkirmishAmerica",
                false,
                "AmericaTankCrusader",
            ),
            // The factory's own team, so the singleton stock team that
            // `BUILD_TEAM` wants has no objects yet.
            team(&mut keys, "USA Factory", "SkirmishAmerica", false, "Dozer"),
        ],
    };
    let slots = [slot(&mut keys, 0, true), slot(&mut keys, 1, false)];
    {
        let mut ctx = new_context(&mut data, &mut keys);
        prepare_skirmish_game_sides(&mut sides, &slots, None, &templates, &mut ctx)?;
    }
    // Retail validates the sides after the slot loop and before
    // `PlayerList::newGame` (`reference/ea-GameLogic.cpp:1460-1490`).
    sides.validate_sides(&mut keys)?;

    // The AI's side keeps the slot's unqualified name, the player lookup
    // key; only its `m_playerName` is qualified.
    let ai_side = sides
        .sides
        .iter()
        .find(|side| read(&mut keys, &side.dict, "playerName").as_deref() == Some(b"player1"))
        .expect("the computer slot's side");
    assert_eq!(
        read(&mut keys, &ai_side.dict, "playerName").unwrap(),
        b"player1"
    );

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    {
        let mut ctx = new_context(&mut data, &mut keys);
        players.new_game(&mut teams, &mut sides, &mut ctx)?;
    }
    let ai = players
        .find_player_with_name_key(keys.name_to_key(b"player1"))
        .expect("the AI player is keyed by the unqualified name");
    assert_eq!(players.players[ai].name, b"SkirmishAmerica1");
    assert_eq!(players.players[ai].player_type, PlayerType::Computer);
    assert_eq!(
        players.players[ai].ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Skirmish)
    );
    assert_eq!(players.players[ai].mp_start_index, 1);

    // `validateSides` ran before `initFromDict`, so the AI's removed slot
    // default team is not re-added (`reference/ea-GameLogic.cpp:1485-1492`).
    assert!(
        !sides
            .teams
            .iter()
            .any(|team| read(&mut keys, team, "teamName").as_deref() == Some(b"teamplayer1")),
        "the AI must not keep a teamplayer1 prototype"
    );
    assert!(
        !teams
            .prototypes
            .iter()
            .any(|prototype| prototype.name == b"teamplayer1"),
        "the AI must not get a teamplayer1 prototype"
    );
    // The qualified name is carried out of band: retail only changes
    // `m_playerName` and allocates no `playerQualifiedName` key
    // (`reference/ea-Player.cpp:817-819,923`).
    for key in 1..keys.next_id() {
        assert_ne!(
            keys.key_to_name(key),
            Some(b"playerQualifiedName".as_slice())
        );
    }

    for name in [
        &b"teamSkirmishAmerica1"[..],
        b"USA CT - Tank 11",
        b"USA Factory1",
    ] {
        let proto = teams
            .prototypes
            .iter()
            .position(|prototype| prototype.name == name)
            .unwrap_or_else(|| panic!("{}", String::from_utf8_lossy(name)));
        assert_eq!(
            teams.prototypes[proto].owner,
            ai,
            "{} must belong to the AI",
            String::from_utf8_lossy(name)
        );
        assert!(
            !players.players[0].team_prototypes.contains(&proto),
            "{} must not belong to the neutral player",
            String::from_utf8_lossy(name)
        );
        assert!(players.players[ai].team_prototypes.contains(&proto));
    }
    let default = players.players[ai].default_team.expect("a default team");
    assert_eq!(
        teams.prototypes[teams.teams[default].prototype].name,
        b"teamSkirmishAmerica1"
    );

    // `BUILD_TEAM` from a script queues the stock team on the player its
    // prototype belongs to, through the real action dispatch.
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, None);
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
    let barracks = ctx.things.find_index(b"Barracks").unwrap();
    let factory_team = ctx
        .teams
        .find_team(b"USA Factory1", ctx.name_keys)
        .expect("the AI factory team");
    let factory = new_object(&mut list, &mut ctx, barracks, Some(factory_team), 0)?;
    list.objects[factory].command_set_override = b"BarracksSet".to_vec();
    let factory_id = list.objects[factory].id;
    ctx.players.players[ai].build_list.push(BuildListInfo {
        template_name: b"Barracks".to_vec(),
        location: [0.0; 3],
        object_id: factory_id,
        ..BuildListInfo::default()
    });
    ctx.players.players[ai].can_build_units = true;
    ctx.players.players[ai].energy_production = 10;
    ctx.players.players[ai].money = 10_000;

    let build = ScriptList {
        scripts: vec![script(
            "BuildTeam",
            vec![ScriptAction {
                action_type: action::BUILD_TEAM,
                parameters: vec![Parameter {
                    string: b"teamSkirmishAmerica1".to_vec(),
                    ..Parameter::new(parameter::TEAM, 0)
                }],
            }],
        )],
        groups: Vec::new(),
    };
    let mut side_scripts = vec![None; ctx.players.players.len()];
    side_scripts[ai] = Some(&build);
    list.scripts = Some(script_engine::new_map(
        ctx.teams,
        ctx.name_keys,
        ctx.random,
        &side_scripts,
    ));
    script_engine::update(&mut list, &mut ctx)?;

    let queued = &ctx.players.players[ai]
        .ai
        .as_ref()
        .expect("the skirmish AI")
        .team_build_queue;
    assert_eq!(queued.len(), 1);
    let queued_team = queued[0].team;
    assert_eq!(
        ctx.teams.prototypes[ctx.teams.teams[queued_team].prototype].name,
        b"teamSkirmishAmerica1"
    );
    assert!(ctx.players.players[0].ai.is_none());
    assert!(ctx.players.players[0].build_list.is_empty());
    Ok(())
}

#[test]
fn marked_side_without_saved_skirmish_sides_is_forced_human() -> io::Result<()> {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);

    // A direct `new_game`, as for a campaign map: no skirmish sides were
    // saved, so `Player::initFromDict` finds none of this side's faction
    // and forces the marked side human (`reference/ea-Player.cpp:824-844`).
    let mut sides = SidesList {
        sides: vec![
            side(&mut keys, "", "", None),
            side(&mut keys, "AI", "FactionAmerica", None),
        ],
        teams: Vec::new(),
    };
    sides.sides[1]
        .dict
        .set(keys.name_to_key(b"playerIsSkirmish"), DictValue::Bool(true));
    sides.sides[1]
        .dict
        .set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(false));
    sides.validate_sides(&mut keys)?;

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    {
        let mut ctx = new_context(&mut data, &mut keys);
        players.new_game(&mut teams, &mut sides, &mut ctx)?;
    }
    let ai = players
        .find_player_with_name_key(keys.name_to_key(b"AI"))
        .expect("the marked side keeps its unqualified name key");
    assert_eq!(players.players[ai].player_type, PlayerType::Human);
    assert_eq!(players.players[ai].ai, None);
    assert_eq!(players.players[ai].name, b"AI");
    Ok(())
}

/// Opt-in: `OXIDE_HOUR_INSTALL=<Zero Hour dir>
/// [OXIDE_HOUR_BASE_INSTALL=<Generals dir>]`. Reads the stock INIs and
/// `Data\Scripts\SkirmishScripts.scb`; the copied America teams are the
/// stock ones.
#[test]
fn stock_skirmish_scripts_assign_the_america_teams_to_the_ai() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;

    let mut data = GameData::default();
    for name in [
        &b"Data\\INI\\Default\\GameData.ini"[..],
        b"Data\\INI\\GameData.ini",
        b"Data\\INI\\Default\\Science.ini",
        b"Data\\INI\\Science.ini",
        b"Data\\INI\\Default\\Multiplayer.ini",
        b"Data\\INI\\Multiplayer.ini",
        b"Data\\INI\\Default\\PlayerTemplate.ini",
        b"Data\\INI\\PlayerTemplate.ini",
    ] {
        let mut bytes = Vec::new();
        assert!(
            fs.copy(name, &mut bytes)?.is_some(),
            "missing {}",
            String::from_utf8_lossy(name)
        );
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(name)));
    }
    let mut standard = Vec::new();
    assert!(
        fs.copy(b"Data\\Scripts\\SkirmishScripts.scb", &mut standard)?
            .is_some(),
        "the installation has no Data\\Scripts\\SkirmishScripts.scb"
    );

    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut sides = SidesList {
        sides: vec![
            side(&mut keys, "", "", None),
            side(&mut keys, "SkirmishAmerica", "FactionAmerica", None),
        ],
        teams: Vec::new(),
    };
    let slots = [slot(&mut keys, 0, true), slot(&mut keys, 1, false)];
    {
        let mut ctx = new_context(&mut data, &mut keys);
        prepare_skirmish_game_sides(&mut sides, &slots, Some(&standard), &templates, &mut ctx)?;
    }
    sides.validate_sides(&mut keys)?;

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    {
        let mut ctx = new_context(&mut data, &mut keys);
        players.new_game(&mut teams, &mut sides, &mut ctx)?;
    }
    let ai = players
        .find_player_with_name_key(keys.name_to_key(b"player1"))
        .expect("the AI player is keyed by the unqualified name");
    assert_eq!(players.players[ai].name, b"SkirmishAmerica1");
    assert_eq!(
        players.players[ai].ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Skirmish)
    );

    for name in [
        &b"teamSkirmishAmerica1"[..],
        b"USA Replace Dozer1",
        b"USA CT - Tank 11",
        b"USA E 1ST Wave1",
    ] {
        let proto = teams
            .prototypes
            .iter()
            .position(|prototype| prototype.name == name)
            .unwrap_or_else(|| panic!("missing copied team {}", String::from_utf8_lossy(name)));
        assert_eq!(
            teams.prototypes[proto].owner,
            ai,
            "{} must belong to the AI",
            String::from_utf8_lossy(name)
        );
        assert!(
            !players.players[0].team_prototypes.contains(&proto),
            "{} must not belong to the neutral player",
            String::from_utf8_lossy(name)
        );
        assert!(players.players[ai].team_prototypes.contains(&proto));
    }
    Ok(())
}
