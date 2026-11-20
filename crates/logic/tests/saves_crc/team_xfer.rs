//! `CHUNK_TeamFactory` save/load: `TeamFactory::xfer` version 1,
//! `TeamPrototype::xfer` version 2, `Team::xfer` version 1, the relation
//! maps and the member/waypoint load post-processing.
//!
//! See `reference/community-Team.cpp:90-143`, `:432-542`, `:776-788`,
//! `:1192-1286` and `:2571-2745`, and
//! `reference/community-Player.cpp:234-287`.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_core::xfer::{XferLoad, XferSave};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::{PendingTeamMembers, TeamFactory};
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;
use std::io::Cursor;

const INI: &str = "\
PlayerTemplate FactionAmerica
  Side = America
End
PlayerTemplate FactionGLA
  Side = GLA
End
Object TestObject
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End
";

fn text(value: &str) -> DictValue {
    DictValue::AsciiString(value.into())
}

fn side(keys: &mut NameKeyGenerator, name: &str, faction: &str) -> SidesInfo {
    let mut dict = Dict::default();
    dict.set(keys.name_to_key(b"playerName"), text(name));
    if !faction.is_empty() {
        dict.set(keys.name_to_key(b"playerFaction"), text(faction));
    }
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

struct Fixture {
    data: GameData,
    keys: NameKeyGenerator,
    sides: SidesList,
    waypoints: Vec<Waypoint>,
    players: PlayerList,
    teams: TeamFactory,
}

impl Fixture {
    fn new() -> Self {
        let mut data = GameData::default();
        data.init_upgrade_center();
        data.load_ini(INI.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        sides.sides.push(side(&mut keys, "", ""));
        sides
            .sides
            .push(side(&mut keys, "Player_1", "FactionAmerica"));
        sides.sides.push(side(&mut keys, "Player_2", "FactionGLA"));
        let players = PlayerList::new(&mut keys);
        Self {
            data,
            keys,
            sides,
            waypoints: Vec::new(),
            players,
            teams: TeamFactory::default(),
        }
    }

    fn add_team(&mut self, name: &str, owner: &str, singleton: bool) {
        let mut dict = Dict::default();
        dict.set(self.keys.name_to_key(b"teamName"), text(name));
        dict.set(self.keys.name_to_key(b"teamOwner"), text(owner));
        dict.set(
            self.keys.name_to_key(b"teamIsSingleton"),
            DictValue::Bool(singleton),
        );
        self.sides.teams.push(dict);
    }

    fn add_waypoint(&mut self, id: u32, name: &str) {
        self.waypoints.push(Waypoint {
            id,
            name: name.into(),
            location: [0.0; 3],
            path_labels: Default::default(),
            bi_directional: false,
            links: Vec::new(),
        });
    }

    fn new_game(&mut self) {
        let Self {
            data,
            keys,
            sides,
            waypoints,
            players,
            teams,
        } = self;
        let mut ctx = NewGameContext {
            name_keys: keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints,
        };
        players.new_game(teams, sides, &mut ctx).unwrap();
    }

    fn reload(&mut self) {
        self.teams.reset();
        self.new_game();
    }

    fn find(&mut self, name: &str) -> usize {
        self.teams
            .find_team_prototype(name.as_bytes(), &mut self.keys)
            .unwrap()
    }

    fn instance(&mut self, name: &str) -> usize {
        let prototype = self.find(name);
        self.teams.prototypes[prototype].instances[0]
    }
}

fn one_team_fixture() -> Fixture {
    let mut fixture = Fixture::new();
    fixture.add_team("Alpha", "Player_1", true);
    fixture.new_game();
    fixture
}

fn make_objects(fixture: &mut Fixture, team: usize, count: usize) -> ObjectList {
    let Fixture {
        data,
        keys,
        players,
        teams,
        ..
    } = fixture;
    let template = data.things.find_index(b"TestObject").unwrap();
    let mut list = ObjectList::default();
    let mut random = Random::new(0);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players,
        teams,
        name_keys: keys,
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
    for _ in 0..count {
        new_object(&mut list, &mut ctx, template, Some(team), 0).unwrap();
    }
    list
}

fn save(fixture: &mut Fixture, objects: &mut ObjectList) -> Vec<u8> {
    let Fixture {
        teams, waypoints, ..
    } = fixture;
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    let pending = teams.xfer(&mut xfer, objects, waypoints).unwrap();
    assert!(pending.is_empty());
    xfer.into_inner().into_inner()
}

fn load(fixture: &mut Fixture, objects: &mut ObjectList, bytes: &[u8]) -> Vec<PendingTeamMembers> {
    let Fixture {
        teams, waypoints, ..
    } = fixture;
    let mut xfer = XferLoad::new(Cursor::new(bytes.to_vec()));
    teams.xfer(&mut xfer, objects, waypoints).unwrap()
}

fn load_error(fixture: &mut Fixture, objects: &mut ObjectList, bytes: &[u8]) -> std::io::Error {
    let Fixture {
        teams, waypoints, ..
    } = fixture;
    let mut xfer = XferLoad::new(Cursor::new(bytes.to_vec()));
    teams.xfer(&mut xfer, objects, waypoints).unwrap_err()
}

// ---------------------------------------------------------------------------
// A layout reader, so the tests can check the bytes at the original offsets.

struct Reader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    fn take(&mut self, count: usize) -> &'a [u8] {
        let start = self.pos;
        self.pos += count;
        &self.bytes[start..self.pos]
    }

    fn u8(&mut self) -> u8 {
        self.take(1)[0]
    }

    fn bool(&mut self) -> bool {
        self.u8() != 0
    }

    fn u16(&mut self) -> u16 {
        u16::from_le_bytes(self.take(2).try_into().unwrap())
    }

    fn u32(&mut self) -> u32 {
        u32::from_le_bytes(self.take(4).try_into().unwrap())
    }

    fn i32(&mut self) -> i32 {
        i32::from_le_bytes(self.take(4).try_into().unwrap())
    }

    fn ascii(&mut self) -> Vec<u8> {
        let len = usize::from(self.u8());
        self.take(len).to_vec()
    }
}

#[derive(Debug)]
struct TeamLayout {
    id_offset: usize,
    id: u32,
    member_count: u16,
    member_ids: Vec<u32>,
    state: Vec<u8>,
    entered_or_exited: bool,
    active: bool,
    created: bool,
    check_enemy_sighted: bool,
    see_enemy: bool,
    prev_see_enemy: bool,
    was_idle: bool,
    destroy_threshold: i32,
    cur_units: i32,
    waypoint_offset: usize,
    waypoint_id: u32,
    generic_count_offset: usize,
    generic_count: u16,
    generic_scripts: Vec<bool>,
    recruitable: Option<bool>,
    common_attack_target: u32,
    team_relation_count_offset: usize,
    team_relations: Vec<(u32, i32)>,
    player_relations: Vec<(i32, i32)>,
}

#[derive(Debug)]
struct PrototypeLayout {
    id: u32,
    version_offset: usize,
    version: u8,
    owner_offset: usize,
    owner: i32,
    attack_name_offset: usize,
    attack_name: Vec<u8>,
    production_condition_always_false: bool,
    production_priority: i32,
    teams: Vec<TeamLayout>,
}

#[derive(Debug)]
struct FactoryLayout {
    unique_team_id: u32,
    prototype_count: u16,
    prototypes: Vec<PrototypeLayout>,
}

fn parse(bytes: &[u8]) -> FactoryLayout {
    let mut reader = Reader::new(bytes);
    assert_eq!(reader.u8(), 1);
    let unique_team_id = reader.u32();
    let prototype_count = reader.u16();
    let mut prototypes = Vec::new();
    for _ in 0..prototype_count {
        let id = reader.u32();
        let version_offset = reader.pos;
        let version = reader.u8();
        let owner_offset = reader.pos;
        let owner = reader.i32();
        let attack_name_offset = reader.pos;
        let attack_name = reader.ascii();
        let production_condition_always_false = reader.bool();
        assert_eq!(reader.u8(), 1);
        let production_priority = reader.i32();
        let instance_count = reader.u16();
        let mut teams = Vec::new();
        for _ in 0..instance_count {
            // `TeamPrototype::xfer` writes the instance ID before the
            // `Team` snapshot, whose own first field is the same ID.
            let instance_id = reader.u32();
            assert_eq!(reader.u8(), 1);
            let id_offset = reader.pos;
            let id = reader.u32();
            assert_eq!(instance_id, id);
            let member_count = reader.u16();
            let member_ids = (0..member_count).map(|_| reader.u32()).collect();
            let state = reader.ascii();
            let entered_or_exited = reader.bool();
            let active = reader.bool();
            let created = reader.bool();
            let check_enemy_sighted = reader.bool();
            let see_enemy = reader.bool();
            let prev_see_enemy = reader.bool();
            let was_idle = reader.bool();
            let destroy_threshold = reader.i32();
            let cur_units = reader.i32();
            let waypoint_offset = reader.pos;
            let waypoint_id = reader.u32();
            let generic_count_offset = reader.pos;
            let generic_count = reader.u16();
            let generic_scripts = (0..generic_count).map(|_| reader.bool()).collect();
            let recruitable_set = reader.bool();
            let recruitable = reader.bool();
            let common_attack_target = reader.u32();
            assert_eq!(reader.u8(), 1);
            let team_relation_count_offset = reader.pos;
            let team_relation_count = reader.u16();
            let team_relations = (0..team_relation_count)
                .map(|_| (reader.u32(), reader.i32()))
                .collect();
            assert_eq!(reader.u8(), 1);
            let player_relation_count = reader.u16();
            let player_relations = (0..player_relation_count)
                .map(|_| (reader.i32(), reader.i32()))
                .collect();
            teams.push(TeamLayout {
                id_offset,
                id,
                member_count,
                member_ids,
                state,
                entered_or_exited,
                active,
                created,
                check_enemy_sighted,
                see_enemy,
                prev_see_enemy,
                was_idle,
                destroy_threshold,
                cur_units,
                waypoint_offset,
                waypoint_id,
                generic_count_offset,
                generic_count,
                generic_scripts,
                recruitable: recruitable_set.then_some(recruitable),
                common_attack_target,
                team_relation_count_offset,
                team_relations,
                player_relations,
            });
        }
        prototypes.push(PrototypeLayout {
            id,
            version_offset,
            version,
            owner_offset,
            owner,
            attack_name_offset,
            attack_name,
            production_condition_always_false,
            production_priority,
            teams,
        });
    }
    assert_eq!(reader.pos, bytes.len());
    FactoryLayout {
        unique_team_id,
        prototype_count,
        prototypes,
    }
}

// ---------------------------------------------------------------------------

#[test]
fn factory_writes_unique_prototypes_in_name_key_order() {
    let mut fixture = Fixture::new();
    // Key the names in the order that is *not* the creation order, so the
    // map's sorted iteration is distinguishable from the Vec's.
    let alpha_key = fixture.keys.name_to_key(b"Alpha");
    let zulu_key = fixture.keys.name_to_key(b"Zulu");
    assert!(alpha_key < zulu_key);
    fixture.add_team("Zulu", "Player_1", false);
    fixture.add_team("Alpha", "Player_2", false);
    fixture.add_team("Zulu", "Player_1", false);
    fixture.new_game();
    assert_eq!(fixture.teams.prototypes.len(), 3);

    let alpha = fixture.find("Alpha");
    let zulu = fixture.find("Zulu");
    let duplicate = 2;
    let (alpha_id, zulu_id, duplicate_id) = (
        fixture.teams.prototypes[alpha].id,
        fixture.teams.prototypes[zulu].id,
        fixture.teams.prototypes[duplicate].id,
    );
    assert_ne!(zulu_id, duplicate_id);

    let mut objects = ObjectList::default();
    let bytes = save(&mut fixture, &mut objects);
    let layout = parse(&bytes);
    assert_eq!(layout.unique_team_id, fixture.teams.unique_team_id);
    assert_eq!(layout.prototype_count, 2);
    assert_eq!(
        layout.prototypes.iter().map(|p| p.id).collect::<Vec<_>>(),
        [alpha_id, zulu_id]
    );
    assert!(layout.prototypes.iter().all(|p| p.id != duplicate_id));
    // Owners still come from the map's players.
    assert_eq!(
        layout
            .prototypes
            .iter()
            .map(|p| p.owner)
            .collect::<Vec<_>>(),
        [2, 1]
    );
}

#[test]
fn factory_round_trips_prototypes_and_instances() {
    let mut fixture = Fixture::new();
    fixture.add_team("Alpha", "Player_1", true);
    fixture.add_team("Bravo", "Player_2", true);
    fixture.add_team("Charlie", "", false);
    fixture.new_game();

    let alpha = fixture.find("Alpha");
    let bravo = fixture.find("Bravo");
    let charlie = fixture.find("Charlie");
    assert_eq!(fixture.teams.prototypes[alpha].instances.len(), 1);
    assert_eq!(fixture.teams.prototypes[bravo].instances.len(), 1);
    assert!(fixture.teams.prototypes[charlie].instances.is_empty());
    let alpha_team = fixture.teams.prototypes[alpha].instances[0];
    let bravo_team = fixture.teams.prototypes[bravo].instances[0];

    fixture.teams.prototypes[alpha].attack_priority_name = b"AttackAlpha".to_vec();
    fixture.teams.prototypes[alpha].template.production_priority = 7;
    fixture.teams.prototypes[bravo].attack_priority_name = b"AttackBravo".to_vec();
    fixture.teams.prototypes[bravo].template.production_priority = -4;

    {
        let team = &mut fixture.teams.teams[alpha_team];
        team.active = true;
        team.created = true;
        team.check_enemy_sighted = true;
        team.see_enemy = true;
        team.prev_see_enemy = true;
        team.was_idle = true;
        team.destroy_threshold = -3;
        team.cur_units = 11;
        team.state = b"Attacking".to_vec();
        team.recruitable = Some(false);
        team.common_attack_target = 0x0102_0304;
    }
    fixture.teams.teams[bravo_team].recruitable = None;

    let mut objects = ObjectList::default();
    objects.teams_entered_or_exited.insert(bravo_team);
    let mut attempted = [true; 16];
    attempted[3] = false;
    attempted[15] = false;
    objects
        .team_generic_script_attempted
        .insert(alpha_team, attempted);

    let alpha_team_id = fixture.teams.teams[alpha_team].id;
    let bravo_team_id = fixture.teams.teams[bravo_team].id;
    let bytes = save(&mut fixture, &mut objects);
    let layout = parse(&bytes);
    assert_eq!(layout.prototypes.len(), 3);
    let alpha_layout = layout
        .prototypes
        .iter()
        .find(|p| p.id == fixture.teams.prototypes[alpha].id)
        .unwrap();
    assert_eq!(alpha_layout.version, 2);
    assert_eq!(alpha_layout.attack_name, b"AttackAlpha");
    assert_eq!(alpha_layout.production_priority, 7);
    assert!(!alpha_layout.production_condition_always_false);
    assert_eq!(alpha_layout.teams[0].id, alpha_team_id);
    assert!(alpha_layout.teams[0].active);
    assert!(alpha_layout.teams[0].created);
    assert!(alpha_layout.teams[0].check_enemy_sighted);
    assert!(alpha_layout.teams[0].see_enemy);
    assert!(alpha_layout.teams[0].prev_see_enemy);
    assert!(alpha_layout.teams[0].was_idle);
    assert_eq!(alpha_layout.teams[0].destroy_threshold, -3);
    assert_eq!(alpha_layout.teams[0].cur_units, 11);
    assert_eq!(alpha_layout.teams[0].state, b"Attacking");
    assert_eq!(alpha_layout.teams[0].common_attack_target, 0x0102_0304);
    assert_eq!(alpha_layout.teams[0].recruitable, Some(false));
    assert_eq!(alpha_layout.teams[0].generic_count, 16);
    assert_eq!(alpha_layout.teams[0].generic_scripts, attempted);
    let bravo_layout = layout
        .prototypes
        .iter()
        .find(|p| p.id == fixture.teams.prototypes[bravo].id)
        .unwrap();
    assert_eq!(bravo_layout.attack_name, b"AttackBravo");
    assert_eq!(bravo_layout.production_priority, -4);
    assert_eq!(bravo_layout.teams[0].id, bravo_team_id);
    assert!(bravo_layout.teams[0].entered_or_exited);
    assert!(!alpha_layout.teams[0].entered_or_exited);

    fixture.reload();
    let mut loaded_objects = ObjectList::default();
    let pending = load(&mut fixture, &mut loaded_objects, &bytes);
    assert!(pending.is_empty());
    fixture
        .teams
        .load_post_process(&loaded_objects, &pending)
        .unwrap();

    let alpha = fixture.find("Alpha");
    let bravo = fixture.find("Bravo");
    let charlie = fixture.find("Charlie");
    assert_eq!(fixture.teams.prototypes[alpha].owner, 1);
    assert_eq!(fixture.teams.prototypes[bravo].owner, 2);
    assert_eq!(fixture.teams.prototypes[charlie].owner, 0);
    assert_eq!(
        fixture.teams.prototypes[alpha].attack_priority_name,
        b"AttackAlpha"
    );
    assert_eq!(
        fixture.teams.prototypes[alpha].template.production_priority,
        7
    );
    assert_eq!(
        fixture.teams.prototypes[bravo].attack_priority_name,
        b"AttackBravo"
    );
    assert_eq!(
        fixture.teams.prototypes[bravo].template.production_priority,
        -4
    );
    assert_eq!(fixture.teams.prototypes[alpha].instances, [alpha_team]);
    assert_eq!(fixture.teams.prototypes[bravo].instances, [bravo_team]);
    assert!(fixture.teams.prototypes[charlie].instances.is_empty());
    assert_eq!(fixture.teams.teams[alpha_team].id, alpha_team_id);
    assert_eq!(fixture.teams.teams[bravo_team].id, bravo_team_id);

    let team = &fixture.teams.teams[alpha_team];
    assert!(team.active);
    assert!(team.created);
    assert!(team.check_enemy_sighted);
    assert!(team.see_enemy);
    assert!(team.prev_see_enemy);
    assert!(team.was_idle);
    assert_eq!(team.destroy_threshold, -3);
    assert_eq!(team.cur_units, 11);
    assert_eq!(team.state, b"Attacking");
    assert_eq!(team.recruitable, Some(false));
    assert_eq!(team.common_attack_target, 0x0102_0304);
    assert_eq!(fixture.teams.teams[bravo_team].recruitable, None);
    assert_eq!(
        loaded_objects
            .team_generic_script_attempted
            .get(&alpha_team),
        Some(&attempted)
    );
    assert!(loaded_objects.teams_entered_or_exited.contains(&bravo_team));
    assert!(!loaded_objects.teams_entered_or_exited.contains(&alpha_team));

    // `TeamFactory::loadPostProcess` continues the counters past the
    // highest loaded IDs.
    let highest_prototype = fixture
        .teams
        .prototypes
        .iter()
        .map(|prototype| prototype.id)
        .max()
        .unwrap();
    assert_eq!(
        fixture.teams.unique_team_prototype_id,
        highest_prototype + 1
    );
    assert_eq!(
        fixture.teams.unique_team_id,
        alpha_team_id.max(bravo_team_id) + 1
    );
}

#[test]
fn instances_keep_the_newest_first_file_order_when_created_on_load() {
    let mut fixture = Fixture::new();
    fixture.add_team("Alpha", "Player_1", false);
    fixture.new_game();
    let alpha = fixture.find("Alpha");
    assert!(fixture.teams.prototypes[alpha].instances.is_empty());

    let first = fixture
        .teams
        .create_team(b"Alpha", &mut fixture.keys)
        .unwrap();
    let second = fixture
        .teams
        .create_team(b"Alpha", &mut fixture.keys)
        .unwrap();
    // `createInactiveTeam` prepends each new team.
    assert_eq!(fixture.teams.prototypes[alpha].instances, [second, first]);
    let first_id = fixture.teams.teams[first].id;
    let second_id = fixture.teams.teams[second].id;
    // The newest team is written first, but its override names the older
    // team that has not been created yet on a load into a fresh factory.
    fixture.teams.teams[second]
        .team_relations
        .insert(first, Relationship::Enemies);

    let mut objects = ObjectList::default();
    let bytes = save(&mut fixture, &mut objects);
    let layout = parse(&bytes);
    assert_eq!(
        layout.prototypes[0]
            .teams
            .iter()
            .map(|team| team.id)
            .collect::<Vec<_>>(),
        [second_id, first_id]
    );

    fixture.reload();
    let alpha = fixture.find("Alpha");
    assert!(fixture.teams.prototypes[alpha].instances.is_empty());
    let mut objects = ObjectList::default();
    let pending = load(&mut fixture, &mut objects, &bytes);
    assert!(pending.is_empty());
    let alpha = fixture.find("Alpha");
    assert_eq!(
        fixture.teams.prototypes[alpha]
            .instances
            .iter()
            .map(|&team| fixture.teams.teams[team].id)
            .collect::<Vec<_>>(),
        [second_id, first_id]
    );
    let loaded_second = fixture.teams.prototypes[alpha].instances[0];
    let loaded_first = fixture.teams.prototypes[alpha].instances[1];
    assert_eq!(
        fixture.teams.teams[loaded_second]
            .team_relations
            .get(&loaded_first),
        Some(&Relationship::Enemies)
    );
}

#[test]
fn members_and_relations_save_in_their_original_order() {
    let mut fixture = Fixture::new();
    fixture.add_team("Alpha", "Player_1", true);
    fixture.add_team("Bravo", "Player_2", true);
    fixture.add_team("Charlie", "Player_1", true);
    fixture.new_game();

    let alpha = fixture.find("Alpha");
    let bravo = fixture.find("Bravo");
    let charlie = fixture.find("Charlie");
    let alpha_team = fixture.teams.prototypes[alpha].instances[0];
    let bravo_team = fixture.teams.prototypes[bravo].instances[0];
    let charlie_team = fixture.teams.prototypes[charlie].instances[0];
    let bravo_id = fixture.teams.teams[bravo_team].id;
    let charlie_id = fixture.teams.teams[charlie_team].id;

    let mut objects = make_objects(&mut fixture, alpha_team, 3);
    let object_ids: Vec<u32> = objects.objects.iter().map(|object| object.id).collect();
    assert_eq!(object_ids, [1, 2, 3]);
    // Newest first, deliberately not ascending.
    fixture.teams.teams[alpha_team].members = vec![2, 0, 1];
    fixture.teams.teams[alpha_team]
        .team_relations
        .insert(bravo_team, Relationship::Enemies);
    fixture.teams.teams[alpha_team]
        .team_relations
        .insert(charlie_team, Relationship::Allies);
    fixture.teams.teams[alpha_team]
        .player_relations
        .insert(1, Relationship::Neutral);

    let bytes = save(&mut fixture, &mut objects);
    let layout = parse(&bytes);
    let alpha_layout = layout
        .prototypes
        .iter()
        .find(|prototype| prototype.id == fixture.teams.prototypes[alpha].id)
        .unwrap();
    let team = &alpha_layout.teams[0];
    assert_eq!(team.member_count, 3);
    assert_eq!(team.member_ids, [3, 1, 2]);
    assert_eq!(team.team_relations, [(bravo_id, 0), (charlie_id, 2)]);
    assert_eq!(team.player_relations, [(1, 1)]);

    fixture.reload();
    let alpha = fixture.find("Alpha");
    let alpha_team = fixture.teams.prototypes[alpha].instances[0];
    let mut loaded_objects = make_objects(&mut fixture, alpha_team, 3);
    let pending = load(&mut fixture, &mut loaded_objects, &bytes);
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].team, alpha_team);
    assert_eq!(pending[0].member_ids, [3, 1, 2]);
    // Objects do not set the port's member list during xfer.
    assert!(fixture.teams.teams[alpha_team].members.is_empty());
    fixture
        .teams
        .load_post_process(&loaded_objects, &pending)
        .unwrap();

    let team = &fixture.teams.teams[alpha_team];
    assert_eq!(team.members, [2, 0, 1]);
    assert_eq!(
        team.team_relations.iter().collect::<Vec<_>>(),
        [
            (&(bravo_team), &Relationship::Enemies),
            (&charlie_team, &Relationship::Allies)
        ]
    );
    assert_eq!(
        team.player_relations.iter().collect::<Vec<_>>(),
        [(&1, &Relationship::Neutral)]
    );
}

#[test]
fn deferred_members_resolve_after_the_objects_exist() {
    let mut fixture = one_team_fixture();
    let alpha = fixture.find("Alpha");
    let alpha_team = fixture.teams.prototypes[alpha].instances[0];
    let mut objects = make_objects(&mut fixture, alpha_team, 3);
    let saved_ids: Vec<u32> = (0..3).map(|index| objects.objects[index].id).collect();
    fixture.teams.teams[alpha_team].members = vec![2, 0, 1];

    let bytes = save(&mut fixture, &mut objects);
    fixture.reload();
    let alpha_team = fixture.instance("Alpha");
    let mut loaded_objects = ObjectList::default();
    let pending = load(&mut fixture, &mut loaded_objects, &bytes);
    assert_eq!(
        pending,
        [PendingTeamMembers {
            team: alpha_team,
            member_ids: vec![saved_ids[2], saved_ids[0], saved_ids[1]],
        }]
    );
    assert!(fixture.teams.teams[alpha_team].members.is_empty());

    let loaded_objects = make_objects(&mut fixture, alpha_team, 3);
    assert_eq!(
        loaded_objects
            .objects
            .iter()
            .map(|object| object.id)
            .collect::<Vec<_>>(),
        saved_ids
    );
    fixture
        .teams
        .load_post_process(&loaded_objects, &pending)
        .unwrap();
    assert_eq!(fixture.teams.teams[alpha_team].members, [2, 0, 1]);
}

#[test]
fn waypoints_save_ids_and_load_indexes() {
    let mut fixture = Fixture::new();
    fixture.add_team("Alpha", "Player_1", true);
    fixture.add_waypoint(9, "First");
    fixture.add_waypoint(7, "Second");
    fixture.new_game();

    let alpha = fixture.find("Alpha");
    let alpha_team = fixture.teams.prototypes[alpha].instances[0];
    fixture.teams.teams[alpha_team].current_waypoint = Some(1);

    let mut objects = ObjectList::default();
    let bytes = save(&mut fixture, &mut objects);
    let layout = parse(&bytes);
    let team = &layout.prototypes[0].teams[0];
    assert_eq!(team.waypoint_id, 7);

    fixture.reload();
    let alpha_team = fixture.instance("Alpha");
    let mut loaded_objects = ObjectList::default();
    let pending = load(&mut fixture, &mut loaded_objects, &bytes);
    assert!(pending.is_empty());
    assert_eq!(fixture.teams.teams[alpha_team].current_waypoint, Some(1));

    // With no waypoint 0 in the terrain, an ID of 0 finds nothing.
    let mut zero = bytes.clone();
    zero[team.waypoint_offset..team.waypoint_offset + 4].copy_from_slice(&0u32.to_le_bytes());
    let mut loaded_objects = ObjectList::default();
    let pending = load(&mut fixture, &mut loaded_objects, &zero);
    assert!(pending.is_empty());
    assert_eq!(fixture.teams.teams[alpha_team].current_waypoint, None);
}

#[test]
fn waypoint_id_zero_resolves_when_the_terrain_has_one() {
    let mut fixture = Fixture::new();
    fixture.add_team("Alpha", "Player_1", true);
    fixture.add_waypoint(8, "Eight");
    fixture.add_waypoint(0, "Zero");
    fixture.new_game();

    let alpha = fixture.find("Alpha");
    let alpha_team = fixture.teams.prototypes[alpha].instances[0];
    fixture.teams.teams[alpha_team].current_waypoint = Some(1);

    let mut objects = ObjectList::default();
    let bytes = save(&mut fixture, &mut objects);
    let layout = parse(&bytes);
    assert_eq!(layout.prototypes[0].teams[0].waypoint_id, 0);

    fixture.reload();
    let alpha_team = fixture.instance("Alpha");
    let mut loaded_objects = ObjectList::default();
    let pending = load(&mut fixture, &mut loaded_objects, &bytes);
    assert!(pending.is_empty());
    // `getWaypointByID` has no zero special case, so the ID-0 waypoint is
    // restored rather than treated as no waypoint.
    assert_eq!(fixture.teams.teams[alpha_team].current_waypoint, Some(1));
}

#[test]
fn corrupt_counts_and_ids_are_errors_and_version_one_skips_attack_priority() {
    let mut fixture = one_team_fixture();
    let alpha = fixture.find("Alpha");
    let alpha_team = fixture.teams.prototypes[alpha].instances[0];
    fixture.teams.prototypes[alpha].attack_priority_name = b"Priority".to_vec();
    fixture.teams.teams[alpha_team].active = true;
    fixture.teams.teams[alpha_team]
        .team_relations
        .insert(alpha_team, Relationship::Allies);
    let mut objects = ObjectList::default();
    let bytes = save(&mut fixture, &mut objects);
    let layout = parse(&bytes);
    let prototype = &layout.prototypes[0];
    let team = &prototype.teams[0];
    assert_eq!(prototype.attack_name, b"Priority");

    // Prototype count mismatch.
    let mut bad = bytes.clone();
    bad[5..7].copy_from_slice(&2u16.to_le_bytes());
    let mut fixture = one_team_fixture();
    let mut objects = ObjectList::default();
    assert_eq!(
        load_error(&mut fixture, &mut objects, &bad).kind(),
        std::io::ErrorKind::InvalidData
    );

    // Team ID mismatch.
    let mut bad = bytes.clone();
    let wrong = team.id + 1;
    bad[team.id_offset..team.id_offset + 4].copy_from_slice(&wrong.to_le_bytes());
    let mut fixture = one_team_fixture();
    let mut objects = ObjectList::default();
    assert_eq!(
        load_error(&mut fixture, &mut objects, &bad).kind(),
        std::io::ErrorKind::InvalidData
    );

    // Generic script count other than MAX_GENERIC_SCRIPTS.
    let mut bad = bytes.clone();
    bad[team.generic_count_offset..team.generic_count_offset + 2]
        .copy_from_slice(&15u16.to_le_bytes());
    let mut fixture = one_team_fixture();
    let mut objects = ObjectList::default();
    assert_eq!(
        load_error(&mut fixture, &mut objects, &bad).kind(),
        std::io::ErrorKind::InvalidData
    );

    // Owner index 16 is outside MAX_PLAYER_COUNT.
    let mut bad = bytes.clone();
    bad[prototype.owner_offset..prototype.owner_offset + 4].copy_from_slice(&16i32.to_le_bytes());
    let mut fixture = one_team_fixture();
    let mut objects = ObjectList::default();
    assert_eq!(
        load_error(&mut fixture, &mut objects, &bad).kind(),
        std::io::ErrorKind::InvalidData
    );

    // A relation count that claims an entry the buffer does not have.
    let mut bad = bytes.clone();
    bad.truncate(team.team_relation_count_offset + 2);
    let mut fixture = one_team_fixture();
    let mut objects = ObjectList::default();
    assert_eq!(
        load_error(&mut fixture, &mut objects, &bad).kind(),
        std::io::ErrorKind::UnexpectedEof
    );

    // Version 1 has no attack priority name; the rest still parses.
    let mut old = bytes.clone();
    old[prototype.version_offset] = 1;
    let name_start = prototype.attack_name_offset;
    old.drain(name_start..name_start + 1 + prototype.attack_name.len());
    let mut fixture = one_team_fixture();
    let alpha = fixture.find("Alpha");
    let alpha_team = fixture.teams.prototypes[alpha].instances[0];
    let mut objects = ObjectList::default();
    let pending = load(&mut fixture, &mut objects, &old);
    assert!(pending.is_empty());
    assert_eq!(fixture.teams.prototypes[alpha].attack_priority_name, b"");
    assert!(fixture.teams.teams[alpha_team].active);
    assert_eq!(
        fixture.teams.teams[alpha_team]
            .team_relations
            .get(&alpha_team),
        Some(&Relationship::Allies)
    );
}
