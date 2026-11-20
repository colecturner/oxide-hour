use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_data::thing::KIND_OF_NAMES;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::vfs::find_archives;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::script::{Parameter, Script, ScriptTemplateKeys, THIS_PLAYER};
use oxide_hour_map::script_templates::{action, condition, parameter};
use std::io;
use std::path::Path;

const LABELS: &[&str] = &[
    "SidesList",
    "PlayerScriptsList",
    "ScriptList",
    "Script",
    "ScriptGroup",
    "OrCondition",
    "Condition",
    "ScriptAction",
    "ScriptActionFalse",
    "playerName",
    "teamName",
    "teamOwner",
    "playerAllies",
    "CONDITION_TRUE",
    "NO_SUCH_TEMPLATE",
    "DEBUG_MESSAGE_BOX",
    "CAMERA_LOOK_TOWARD_WAYPOINT",
    "TEAM_INSIDE_AREA_PARTIALLY",
    "SKIRMISH_BUILD_BASE_DEFENSE_FRONT",
    "teamIsSingleton",
];

/// The table-of-contents id of a label.
fn id(label: &str) -> i32 {
    LABELS.iter().position(|l| *l == label).unwrap() as i32 + 1
}

#[derive(Default, Clone)]
struct Body(Vec<u8>);

impl Body {
    fn int(mut self, value: i32) -> Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    fn real(mut self, value: f32) -> Self {
        self.0.extend(value.to_le_bytes());
        self
    }
    fn byte(mut self, value: u8) -> Self {
        self.0.push(value);
        self
    }
    fn string(mut self, value: &str) -> Self {
        self.0.extend((value.len() as u16).to_le_bytes());
        self.0.extend(value.as_bytes());
        self
    }
    fn name_key(self, label: &str) -> Self {
        self.int(id(label) << 8)
    }
    /// A dictionary of ASCII strings.
    fn dict(mut self, pairs: &[(&str, &str)]) -> Self {
        self.0.extend((pairs.len() as u16).to_le_bytes());
        for (key, value) in pairs {
            self = self.int((id(key) << 8) | 3).string(value);
        }
        self
    }
    fn parameter(self, kind: i32, int: i32, string: &str) -> Self {
        self.int(kind).int(int).real(0.5).string(string)
    }
    fn bytes(mut self, data: &[u8]) -> Self {
        self.0.extend(data);
        self
    }
    fn chunk(self, label: &str, version: u16) -> Vec<u8> {
        let mut out = (id(label) as u32).to_le_bytes().to_vec();
        out.extend(version.to_le_bytes());
        out.extend((self.0.len() as i32).to_le_bytes());
        out.extend(self.0);
        out
    }
}

fn file(chunks: &[Vec<u8>]) -> Vec<u8> {
    let mut out = b"CkMp".to_vec();
    out.extend((LABELS.len() as i32).to_le_bytes());
    for (i, label) in LABELS.iter().enumerate() {
        out.push(label.len() as u8);
        out.extend(label.as_bytes());
        out.extend((i as u32 + 1).to_le_bytes());
    }
    out.extend(chunks.concat());
    // An unparsed chunk last, so no chunk under test ends the file (a chunk
    // whose header ends the file is not parsed, and a file without chunks
    // fails to parse).
    out.extend(Body::default().int(0).chunk("Script", 1));
    out
}

fn new_map() -> LogicalMap {
    let mut name_keys = NameKeyGenerator::default();
    let templates = ScriptTemplateKeys::new(&mut name_keys);
    LogicalMap::new(name_keys, templates)
}

fn load(data: &[u8]) -> io::Result<LogicalMap> {
    let mut map = new_map();
    map.load(data)?;
    Ok(map)
}

/// A script chunk with the given condition and action chunks.
fn script(version: u16, name: &str, children: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Body::default()
        .string(name)
        .string("comment")
        .string("")
        .string("")
        .bytes(&[1, 0, 1, 0, 1, 0]);
    if version >= 2 {
        body = body.int(30);
    }
    body.bytes(&children.concat()).chunk("Script", version)
}

/// A side with no build list.
fn side(name: &str) -> Body {
    Body::default().dict(&[("playerName", name)]).int(0)
}

fn sides(version: u16, sides: &[Body], teams: &[Body], scripts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = Body::default().int(sides.len() as i32);
    for side in sides {
        body = body.bytes(&side.0);
    }
    if version >= 2 {
        body = body.int(teams.len() as i32);
        for team in teams {
            body = body.bytes(&team.0);
        }
    }
    body.bytes(&scripts.concat()).chunk("SidesList", version)
}

fn key(map: &mut LogicalMap, name: &str) -> u32 {
    map.name_keys.name_to_key(name.as_bytes())
}

fn ascii(map: &mut LogicalMap, dict: &Dict, name: &str) -> Option<String> {
    match dict.get(key(map, name)) {
        Some(DictValue::AsciiString(value)) => Some(String::from_utf8_lossy(value).into_owned()),
        _ => None,
    }
}

#[test]
fn sides_build_lists_teams_and_scripts_follow_the_original() {
    let condition = Body::default()
        .int(condition::CONDITION_TRUE)
        .name_key("CONDITION_TRUE")
        .int(0)
        .chunk("Condition", 4);
    let or = Body::default().bytes(&condition).chunk("OrCondition", 1);
    let debug = Body::default()
        .int(action::DEBUG_MESSAGE_BOX)
        .name_key("DEBUG_MESSAGE_BOX")
        .int(1)
        .parameter(parameter::TEXT_STRING, 4, "hello")
        .chunk("ScriptAction", 2);
    let no_op = Body::default()
        .int(action::NO_OP)
        .int(0)
        .chunk("ScriptActionFalse", 1);
    let grouped = script(1, "Grouped", &[]);
    let group = Body::default()
        .string("Group")
        .byte(0)
        .byte(1)
        .bytes(&grouped)
        .chunk("ScriptGroup", 2);
    // Version 1 groups have no subroutine flag.
    let old_group = Body::default()
        .string("Old")
        .byte(1)
        .chunk("ScriptGroup", 1);
    let list = Body::default()
        .bytes(&script(2, "Top", &[or, debug, no_op]))
        .bytes(&group)
        .bytes(&old_group)
        .chunk("ScriptList", 1);
    let empty_list = Body::default().chunk("ScriptList", 1);
    // A third list has no side and is dropped.
    let scripts = Body::default()
        .bytes(&list)
        .bytes(&empty_list)
        .bytes(&empty_list)
        .chunk("PlayerScriptsList", 1);
    let builder = Body::default()
        .dict(&[("playerName", "Builder")])
        .int(1)
        .string("Barracks")
        .string("AmericaBarracks")
        .real(10.0)
        .real(20.0)
        .real(30.0)
        .real(1.5)
        .byte(1)
        .int(2)
        .string("OnBuilt")
        .int(50)
        .bytes(&[0, 1, 0]);
    let team = Body::default().dict(&[("teamName", "teamBuilder"), ("teamOwner", "Builder")]);
    let data = file(&[sides(3, &[side(""), builder], &[team], &[scripts])]);
    let mut map = load(&data).unwrap();

    assert_eq!(map.sides.sides.len(), 2);
    let entry = &map.sides.sides[1].build_list[0];
    assert_eq!(entry.building_name, b"Barracks");
    assert_eq!(entry.template_name, b"AmericaBarracks");
    assert_eq!((entry.location, entry.angle), ([10.0, 20.0, 0.0], 1.5));
    assert!(entry.is_initially_built);
    assert_eq!(
        (entry.num_rebuilds, entry.script.as_slice()),
        (2, &b"OnBuilt"[..])
    );
    assert_eq!(entry.health, 50);
    assert_eq!(
        (entry.whiner, entry.unsellable, entry.repairable),
        (false, true, false)
    );

    let list = map.sides.sides[0].scripts.as_ref().unwrap();
    let top: &Script = &list.scripts[0];
    assert_eq!(top.name, b"Top");
    assert_eq!(top.comment, b"comment");
    assert_eq!(
        [
            top.is_active,
            top.is_one_shot,
            top.easy,
            top.normal,
            top.hard,
            top.is_subroutine
        ],
        [true, false, true, false, true, false]
    );
    assert_eq!(top.delay_evaluation_seconds, 30);
    assert_eq!(top.or_conditions.len(), 1);
    assert_eq!(
        top.or_conditions[0][0].condition_type,
        condition::CONDITION_TRUE
    );
    assert_eq!(top.actions[0].action_type, action::DEBUG_MESSAGE_BOX);
    let hello = &top.actions[0].parameters[0];
    assert_eq!(
        (hello.int, hello.real, hello.string.as_slice()),
        (4, 0.5, &b"hello"[..])
    );
    assert!(hello.initialized);
    assert_eq!(top.false_actions[0].action_type, action::NO_OP);
    assert_eq!(list.groups.len(), 2);
    assert_eq!(list.groups[0].name, b"Group");
    assert!(!list.groups[0].is_active && list.groups[0].is_subroutine);
    assert_eq!(list.groups[0].scripts[0].name, b"Grouped");
    assert_eq!(list.groups[0].scripts[0].delay_evaluation_seconds, 0);
    assert!(list.groups[1].is_active && !list.groups[1].is_subroutine);
    let second = map.sides.sides[1].scripts.as_ref().unwrap();
    assert!(second.scripts.is_empty() && second.groups.is_empty());

    // Each player has its default team; the neutral one's was added.
    let teams = map.sides.teams.clone();
    let names: Vec<_> = teams
        .iter()
        .map(|t| ascii(&mut map, t, "teamName"))
        .collect();
    assert_eq!(names, [Some("teamBuilder".into()), Some("team".into())]);
    let singleton = key(&mut map, "teamIsSingleton");
    assert!(teams
        .iter()
        .all(|t| t.get(singleton) == Some(&DictValue::Bool(true))));
}

#[test]
fn conditions_are_rematched_by_name_and_healed() {
    let condition = |version: u16, kind: i32, name: Option<&str>, parameters: &[(i32, &str)]| {
        let mut body = Body::default().int(kind);
        if let Some(name) = name {
            body = body.name_key(name);
        }
        body = body.int(parameters.len() as i32);
        for (kind, string) in parameters {
            body = body.parameter(*kind, 0, string);
        }
        body.chunk("Condition", version)
    };
    let conditions = [
        // A wrong type with a known name takes the name's type.
        condition(4, 99, Some("CONDITION_TRUE"), &[]),
        // An unknown name is false.
        condition(4, condition::CONDITION_TRUE, Some("NO_SUCH_TEMPLATE"), &[]),
        // A parameter count unlike the template's is false.
        condition(3, condition::CONDITION_TRUE, None, &[(parameter::INT, "")]),
        // Version 1 area conditions gain their surfaces.
        condition(
            1,
            condition::TEAM_INSIDE_AREA_PARTIALLY,
            None,
            &[(parameter::TEAM, "t"), (parameter::TRIGGER_AREA, "a")],
        ),
        // The side is put first.
        condition(
            3,
            condition::SKIRMISH_SPECIAL_POWER_READY,
            None,
            &[(parameter::SPECIAL_POWER, "p")],
        ),
    ]
    .concat();
    let or = Body::default().bytes(&conditions).chunk("OrCondition", 1);
    let list = Body::default()
        .bytes(&script(2, "S", &[or]))
        .chunk("ScriptList", 1);
    let scripts = Body::default().bytes(&list).chunk("PlayerScriptsList", 1);
    let map = load(&file(&[sides(3, &[side("")], &[], &[scripts])])).unwrap();
    let read = &map.sides.sides[0].scripts.as_ref().unwrap().scripts[0].or_conditions[0];
    let kinds: Vec<_> = read.iter().map(|c| c.condition_type).collect();
    assert_eq!(
        kinds,
        [
            condition::CONDITION_TRUE,
            condition::CONDITION_FALSE,
            condition::CONDITION_FALSE,
            condition::TEAM_INSIDE_AREA_PARTIALLY,
            condition::SKIRMISH_SPECIAL_POWER_READY,
        ]
    );
    assert!(read[2].parameters.is_empty());
    let surfaces = &read[3].parameters[2];
    assert_eq!(
        (surfaces.parameter_type, surfaces.int),
        (parameter::SURFACES_ALLOWED, 3)
    );
    assert!(!surfaces.initialized);
    let ready = &read[4].parameters;
    assert_eq!(ready[0].string, THIS_PLAYER);
    assert_eq!(ready[1].string, b"p");
}

#[test]
fn actions_are_healed_like_the_original() {
    let action = |kind: i32, name: &str, parameters: &[(i32, i32)]| {
        let mut body = Body::default()
            .int(kind)
            .name_key(name)
            .int(parameters.len() as i32);
        for &(kind, int) in parameters {
            body = body.parameter(kind, int, "");
        }
        body.chunk("ScriptAction", 2)
    };
    let actions = [
        action(
            action::SKIRMISH_BUILD_BASE_DEFENSE_FRONT,
            "SKIRMISH_BUILD_BASE_DEFENSE_FRONT",
            &[(parameter::BOOLEAN, 1)],
        ),
        action(
            action::CAMERA_LOOK_TOWARD_WAYPOINT,
            "CAMERA_LOOK_TOWARD_WAYPOINT",
            &[(parameter::WAYPOINT, 0), (parameter::REAL, 0)],
        ),
        // An unknown name is a no-op.
        action(action::DEBUG_MESSAGE_BOX, "NO_SUCH_TEMPLATE", &[]),
        // The name wins over the type.
        action(
            action::NO_OP,
            "DEBUG_MESSAGE_BOX",
            &[(parameter::TEXT_STRING, 0)],
        ),
    ];
    let list = Body::default()
        .bytes(&script(2, "S", &actions))
        .chunk("ScriptList", 1);
    let scripts = Body::default().bytes(&list).chunk("PlayerScriptsList", 1);
    let map = load(&file(&[sides(3, &[side("")], &[], &[scripts])])).unwrap();
    let read = &map.sides.sides[0].scripts.as_ref().unwrap().scripts[0].actions;
    let kinds: Vec<_> = read.iter().map(|a| a.action_type).collect();
    assert_eq!(
        kinds,
        [
            action::SKIRMISH_BUILD_BASE_DEFENSE_FLANK,
            action::CAMERA_LOOK_TOWARD_WAYPOINT,
            action::NO_OP,
            action::DEBUG_MESSAGE_BOX,
        ]
    );
    assert!(read[0].parameters.is_empty());
    let types: Vec<_> = read[1]
        .parameters
        .iter()
        .map(|p| p.parameter_type)
        .collect();
    assert_eq!(
        types,
        [
            parameter::WAYPOINT,
            parameter::REAL,
            parameter::REAL,
            parameter::REAL,
            parameter::BOOLEAN
        ]
    );
}

/// Reads one parameter as the only one of a `DEBUG_MESSAGE_BOX` action.
fn read_parameter(kind: i32, int: i32, string: &str) -> io::Result<Parameter> {
    let action = Body::default()
        .int(action::DEBUG_MESSAGE_BOX)
        .int(1)
        .parameter(kind, int, string)
        .chunk("ScriptAction", 1);
    let list = Body::default()
        .bytes(&script(2, "S", &[action]))
        .chunk("ScriptList", 1);
    let scripts = Body::default().bytes(&list).chunk("PlayerScriptsList", 1);
    let map = load(&file(&[sides(3, &[side("")], &[], &[scripts])]))?;
    let list = map.sides.sides[0].scripts.as_ref().unwrap();
    Ok(list.scripts[0].actions[0].parameters[0].clone())
}

#[test]
fn parameters_follow_the_original_fix_ups() {
    let read = |kind, int, string| read_parameter(kind, int, string).unwrap();
    assert_eq!(
        read(parameter::OBJECT_TYPE, 0, "FundamentalistTank").string,
        b"GLATank"
    );
    let upgrade = read(parameter::UPGRADE, 0, "Upgrade_GLARebelCaptureBuilding");
    assert_eq!(upgrade.string, b"Upgrade_InfantryCaptureBuilding");
    assert_eq!(
        read(parameter::OBJECT_STATUS, 0, "destroyed").object_status,
        1 << 1
    );
    assert_eq!(
        read(parameter::OBJECT_STATUS, 0, "nonsense").object_status,
        0
    );
    let kind_of = |name| read(parameter::KIND_OF_PARAM, -1, name);
    let index = |name| KIND_OF_NAMES.iter().position(|n| *n == name).unwrap() as i32;
    assert_eq!(kind_of("infantry").int, index("INFANTRY"));
    assert_eq!(kind_of("CRUSHER").int, 0);
    let missile = kind_of("Missile");
    assert_eq!(
        (missile.int, missile.string.as_slice()),
        (index("SMALL_MISSILE"), &b"SMALL_MISSILE"[..])
    );
    assert_eq!(
        read(parameter::KIND_OF_PARAM, 1, "").string,
        KIND_OF_NAMES[1].as_bytes()
    );
    assert!(read_parameter(parameter::KIND_OF_PARAM, 0, "NOT_A_KIND").is_err());
    let coord = Body::default()
        .int(action::DEBUG_MESSAGE_BOX)
        .int(1)
        .int(parameter::COORD3D)
        .real(1.0)
        .real(2.0)
        .real(3.0)
        .chunk("ScriptAction", 1);
    let list = Body::default()
        .bytes(&script(2, "S", &[coord]))
        .chunk("ScriptList", 1);
    let scripts = Body::default().bytes(&list).chunk("PlayerScriptsList", 1);
    let map = load(&file(&[sides(3, &[side("")], &[], &[scripts])])).unwrap();
    let action = &map.sides.sides[0].scripts.as_ref().unwrap().scripts[0].actions[0];
    // The parameter type is not the template's, but only counts are checked.
    assert_eq!(action.parameters[0].coord, [1.0, 2.0, 3.0]);
}

#[test]
fn too_many_script_lists_fail_the_map() {
    let empty_list = Body::default().chunk("ScriptList", 1);
    let scripts = Body::default()
        .bytes(&empty_list.repeat(17))
        .chunk("PlayerScriptsList", 1);
    assert!(load(&file(&[sides(3, &[side("")], &[], &[scripts])])).is_err());
    let scripts = Body::default()
        .bytes(&empty_list.repeat(16))
        .chunk("PlayerScriptsList", 1);
    assert!(load(&file(&[sides(3, &[side("")], &[], &[scripts])])).is_ok());
}

#[test]
fn sides_are_validated_like_the_original() {
    // A map without sides gets the neutral player and its team.
    let mut map = load(&file(&[])).unwrap();
    assert_eq!(map.sides.sides.len(), 1);
    let neutral = map.sides.sides[0].dict.clone();
    assert_eq!(ascii(&mut map, &neutral, "playerName").unwrap(), "");
    let display = key(&mut map, "playerDisplayName");
    let expected: Vec<u16> = "Neutral".encode_utf16().collect();
    assert_eq!(
        neutral.get(display),
        Some(&DictValue::UnicodeString(expected))
    );

    let player = |name: &str, allies: &str| {
        Body::default()
            .dict(&[("playerName", name), ("playerAllies", allies)])
            .int(0)
    };
    let team =
        |name: &str, owner: &str| Body::default().dict(&[("teamName", name), ("teamOwner", owner)]);
    let data = file(&[sides(
        2,
        &[
            player("", ""),
            player("A", "A B nobody\tB"),
            player("B", ""),
        ],
        &[
            // Named like a player: removed.
            team("B", "A"),
            // Owned by no player: made neutral.
            team("raiders", "nobody"),
            // Owning itself: made neutral.
            team("self", "self"),
            // A's default team, with the wrong owner.
            team("teamA", "B"),
        ],
        &[],
    )]);
    let mut map = load(&data).unwrap();
    let a = map.sides.sides[1].dict.clone();
    assert_eq!(ascii(&mut map, &a, "playerAllies").unwrap(), "B B");
    let teams = map.sides.teams.clone();
    let rows: Vec<_> = teams
        .iter()
        .map(|t| {
            (
                ascii(&mut map, t, "teamName").unwrap(),
                ascii(&mut map, t, "teamOwner").unwrap(),
            )
        })
        .collect();
    let expected = [
        ("raiders", ""),
        ("self", ""),
        ("teamA", "A"),
        ("team", ""),
        ("teamB", "B"),
    ];
    assert_eq!(rows, expected.map(|(n, o)| (n.to_string(), o.to_string())));
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Runs the whole logic pass over every stock map. Reads only.
#[test]
fn reads_the_sides_and_scripts_of_every_map_in_a_local_installation() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let mut paths = find_archives(Path::new(&game))?;
    if let Some(base) = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL") {
        paths.extend(find_archives(Path::new(&base))?);
    }
    paths.sort();
    paths.dedup();
    let mut totals = [0usize; 10];
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let name = archive.entries()[index].escaped_name();
            if !name.to_ascii_lowercase().ends_with(".map") {
                continue;
            }
            let mut stored = Vec::new();
            archive.copy_stored(index, &mut stored)?;
            let Ok(data) = read_chunk_file(stored) else {
                continue;
            };
            let map = load(&data).unwrap_or_else(|e| panic!("{name}: {e}"));
            let sides = &map.sides;
            let lists: Vec<_> = sides
                .sides
                .iter()
                .filter_map(|s| s.scripts.as_ref())
                .collect();
            let scripts: Vec<&Script> = lists
                .iter()
                .flat_map(|l| {
                    l.scripts
                        .iter()
                        .chain(l.groups.iter().flat_map(|g| &g.scripts))
                })
                .collect();
            let conditions = scripts
                .iter()
                .flat_map(|s| s.or_conditions.iter().flatten());
            let actions = scripts
                .iter()
                .flat_map(|s| s.actions.iter().chain(&s.false_actions));
            totals[0] += 1;
            totals[1] += sides.sides.len();
            totals[2] += sides
                .sides
                .iter()
                .map(|s| s.build_list.len())
                .sum::<usize>();
            totals[3] += sides.teams.len();
            totals[4] += scripts.len();
            totals[5] += lists.iter().map(|l| l.groups.len()).sum::<usize>();
            for c in conditions {
                totals[6] += 1;
                totals[8] += usize::from(c.condition_type == condition::CONDITION_FALSE);
            }
            for a in actions {
                totals[7] += 1;
                totals[9] += usize::from(a.action_type == action::NO_OP);
            }
        }
    }
    eprintln!("maps, sides, build list entries, teams, scripts, groups, conditions, actions, false conditions, no-ops: {totals:?}");
    // No stock condition or action is invalidated: these are as written.
    assert_eq!(
        totals,
        [171, 1736, 1356, 7810, 23934, 2296, 33918, 82614, 7, 678]
    );
    Ok(())
}
