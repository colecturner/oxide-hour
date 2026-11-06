// TeamFactory create and clear lifecycle.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_data::GameData;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

fn text(value: &str) -> DictValue {
    DictValue::AsciiString(value.into())
}

fn side(dict: Dict) -> SidesInfo {
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn add_player(keys: &mut NameKeyGenerator, sides: &mut SidesList, name: &str) {
    let mut dict = Dict::default();
    dict.set(keys.name_to_key(b"playerName"), text(name));
    dict.set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(true));
    sides.sides.push(side(dict));
}

fn add_team(
    keys: &mut NameKeyGenerator,
    sides: &mut SidesList,
    name: &str,
    owner: &str,
    singleton: bool,
    execute_actions: Option<&str>,
) {
    let mut dict = Dict::default();
    dict.set(keys.name_to_key(b"teamName"), text(name));
    dict.set(keys.name_to_key(b"teamOwner"), text(owner));
    dict.set(
        keys.name_to_key(b"teamIsSingleton"),
        DictValue::Bool(singleton),
    );
    if let Some(condition) = execute_actions {
        dict.set(
            keys.name_to_key(b"teamExecutesActionsOnCreate"),
            DictValue::Bool(true),
        );
        dict.set(
            keys.name_to_key(b"teamProductionCondition"),
            text(condition),
        );
    }
    sides.teams.push(dict);
}

struct Fixture {
    data: GameData,
    keys: NameKeyGenerator,
}

impl Fixture {
    fn new() -> Self {
        let mut data = GameData::default();
        let keys = std::mem::take(&mut data.name_keys);
        Self { data, keys }
    }

    fn new_game(
        &mut self,
        players: &mut PlayerList,
        teams: &mut TeamFactory,
        sides: &mut SidesList,
    ) {
        let mut ctx = NewGameContext {
            name_keys: &mut self.keys,
            player_templates: &mut self.data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &self.data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(teams, sides, &mut ctx).unwrap();
    }
}

fn first_team(teams: &TeamFactory, keys: &mut NameKeyGenerator, name: &[u8]) -> (usize, usize) {
    let prototype = teams.find_team_prototype(name, keys).unwrap();
    let team = teams.prototypes[prototype]
        .instances
        .first()
        .copied()
        .unwrap();
    (prototype, team)
}

#[test]
fn map_load_leaves_singletons_inactive_and_records_their_production_conditions() {
    let mut fixture = Fixture::new();
    let mut sides = SidesList::default();
    sides.sides.push(side(Dict::default()));
    add_player(&mut fixture.keys, &mut sides, "Player_1");
    add_team(
        &mut fixture.keys,
        &mut sides,
        "teamPlayer_1",
        "Player_1",
        true,
        None,
    );
    add_team(
        &mut fixture.keys,
        &mut sides,
        "Ambush",
        "Player_1",
        true,
        Some("Spring"),
    );

    let mut players = PlayerList::new(&mut fixture.keys);
    let mut teams = TeamFactory::default();
    fixture.new_game(&mut players, &mut teams, &mut sides);

    // The default team is the only one map load activates.
    let default_team = players.players[1].default_team.unwrap();
    assert!(teams.teams[default_team].active);
    assert!(teams.teams[default_team].created);

    let (ambush_prototype, ambush) = first_team(&teams, &mut fixture.keys, b"Ambush");
    assert!(teams.prototypes[ambush_prototype].is_singleton);
    assert_eq!(teams.prototypes[ambush_prototype].instances, [ambush]);
    assert!(!teams.teams[ambush].active);
    assert!(!teams.teams[ambush].created);
    // The factory records the production condition; running its script
    // needs a script engine, which the factory does not hold.
    assert_eq!(teams.actions_on_create, [b"Spring".to_vec()]);

    // findTeam returns the empty singleton and does not replace or delete it.
    let found = teams.find_team(b"Ambush", &mut fixture.keys).unwrap();
    assert_eq!(found, ambush);
    assert_eq!(teams.teams.len(), 2);
    assert_eq!(teams.prototypes[ambush_prototype].instances, [ambush]);
}

#[test]
fn create_team_activates_a_singleton_and_records_its_production_condition_each_call() {
    let mut fixture = Fixture::new();
    let mut sides = SidesList::default();
    add_player(&mut fixture.keys, &mut sides, "Player_1");
    add_team(
        &mut fixture.keys,
        &mut sides,
        "teamPlayer_1",
        "Player_1",
        true,
        None,
    );
    add_team(
        &mut fixture.keys,
        &mut sides,
        "Ambush",
        "Player_1",
        true,
        Some("Spring"),
    );

    let mut players = PlayerList::new(&mut fixture.keys);
    let mut teams = TeamFactory::default();
    fixture.new_game(&mut players, &mut teams, &mut sides);
    let (prototype, ambush) = first_team(&teams, &mut fixture.keys, b"Ambush");
    assert_eq!(teams.actions_on_create, [b"Spring".to_vec()]);

    // createTeam calls createInactiveTeam, which keeps the singleton and
    // records its production condition, then activates it.
    let created = teams.create_team(b"Ambush", &mut fixture.keys).unwrap();
    assert_eq!(created, ambush);
    assert!(teams.teams[ambush].active);
    assert!(teams.teams[ambush].created);
    assert_eq!(teams.teams.len(), 2);
    assert_eq!(teams.prototypes[prototype].instances, [ambush]);
    assert_eq!(
        teams.actions_on_create,
        [b"Spring".to_vec(), b"Spring".to_vec()]
    );

    // An already-active singleton is still the same team, and the
    // original still runs the named script's actions.
    let again = teams.create_team(b"Ambush", &mut fixture.keys).unwrap();
    assert_eq!(again, ambush);
    assert!(teams.teams[ambush].created);
    assert_eq!(teams.teams.len(), 2);
    assert_eq!(
        teams.actions_on_create,
        [b"Spring".to_vec(), b"Spring".to_vec(), b"Spring".to_vec()]
    );
}

#[test]
fn create_team_makes_a_new_active_team_for_a_non_singleton() {
    let mut fixture = Fixture::new();
    let mut sides = SidesList::default();
    add_player(&mut fixture.keys, &mut sides, "Player_1");
    add_team(
        &mut fixture.keys,
        &mut sides,
        "teamPlayer_1",
        "Player_1",
        true,
        None,
    );
    add_team(
        &mut fixture.keys,
        &mut sides,
        "Attackers",
        "Player_1",
        false,
        Some("Build"),
    );

    let mut players = PlayerList::new(&mut fixture.keys);
    let mut teams = TeamFactory::default();
    fixture.new_game(&mut players, &mut teams, &mut sides);
    let prototype = teams
        .find_team_prototype(b"Attackers", &mut fixture.keys)
        .unwrap();
    assert!(teams.prototypes[prototype].instances.is_empty());
    assert!(teams.actions_on_create.is_empty());

    let first = teams.create_team(b"Attackers", &mut fixture.keys).unwrap();
    assert!(teams.teams[first].active);
    assert!(teams.teams[first].created);
    assert_eq!(teams.teams.len(), 2);
    assert_eq!(teams.actions_on_create, [b"Build".to_vec()]);

    // A second createTeam makes another team, newest first, and records
    // its production condition once.
    let second = teams.create_team(b"Attackers", &mut fixture.keys).unwrap();
    assert_ne!(second, first);
    assert!(teams.teams[second].active);
    assert!(teams.teams[second].created);
    assert!(teams.teams[first].active);
    assert_eq!(teams.teams.len(), 3);
    assert_eq!(teams.prototypes[prototype].instances, [second, first]);
    assert_eq!(
        teams.actions_on_create,
        [b"Build".to_vec(), b"Build".to_vec()]
    );
    assert_eq!(
        teams.find_team(b"Attackers", &mut fixture.keys),
        Some(second)
    );
}

#[test]
fn clear_and_a_new_game_drop_recorded_production_conditions() {
    let mut fixture = Fixture::new();
    let mut sides = SidesList::default();
    add_player(&mut fixture.keys, &mut sides, "Player_1");
    add_team(
        &mut fixture.keys,
        &mut sides,
        "teamPlayer_1",
        "Player_1",
        true,
        None,
    );
    add_team(
        &mut fixture.keys,
        &mut sides,
        "Ambush",
        "Player_1",
        true,
        Some("Spring"),
    );

    let mut players = PlayerList::new(&mut fixture.keys);
    let mut teams = TeamFactory::default();
    fixture.new_game(&mut players, &mut teams, &mut sides);
    let (first_prototype, first_instance) = first_team(&teams, &mut fixture.keys, b"Ambush");
    let prototype_id = teams.prototypes[first_prototype].id;
    let team_id = teams.teams[first_instance].id;
    assert_eq!(teams.actions_on_create, [b"Spring".to_vec()]);

    // GameLogic::startNewGame calls TeamFactory::reset before
    // PlayerList::newGame: the previously recorded condition does not carry
    // over, and both ids start over.
    teams.reset();
    assert_eq!(
        (teams.unique_team_prototype_id, teams.unique_team_id),
        (0, 0)
    );
    assert!(teams.prototypes.is_empty());
    assert!(teams.teams.is_empty());
    assert!(teams.actions_on_create.is_empty());
    fixture.new_game(&mut players, &mut teams, &mut sides);
    let (second_prototype, second_instance) = first_team(&teams, &mut fixture.keys, b"Ambush");
    assert_eq!(teams.actions_on_create, [b"Spring".to_vec()]);
    assert_eq!(teams.prototypes.len(), 2);
    assert_eq!(teams.teams.len(), 2);
    // The second prototype and team are created after the reset, so their
    // ids restart at the same values rather than continuing past them.
    assert_eq!(teams.prototypes[second_prototype].id, 2);
    assert_eq!(teams.teams[second_instance].id, 2);
    assert_eq!(teams.prototypes[second_prototype].id, prototype_id);
    assert_eq!(teams.teams[second_instance].id, team_id);
    assert!(!teams.teams[second_instance].active);
    assert!(!teams.teams[second_instance].created);

    // clear drops the prototypes, teams and recorded production conditions;
    // the ids keep going, as reset is what starts them over.
    let (next_prototype, next_team) = (teams.unique_team_prototype_id, teams.unique_team_id);
    teams.clear();
    assert!(teams.prototypes.is_empty());
    assert!(teams.teams.is_empty());
    assert!(teams.actions_on_create.is_empty());
    assert_eq!(teams.unique_team_prototype_id, next_prototype);
    assert_eq!(teams.unique_team_id, next_team);
}
